//! Recovery and cleanup for queued rows that failed only because the session could not wake up.
//!
//! CDXC:SessionChat 2026-12-30 WHY:
//! When a sleeping session fails [`MAX_FAILED_HELD_MESSAGE_WAKES`] wake attempts (for example
//! because its saved account login was temporarily unavailable), every held message on it — such
//! as a coordinator thread report or a user message sent while asleep — becomes `state = 'failed'`
//! with `"The session could not be started after 5 tries: …"`. Previously, nothing revisited those
//! rows once the session actually woke up, switched to a working agent or account, or accepted new
//! turns, so an old `startupSend: true, state: "failed"` thread report stayed permanently pinned at
//! the very bottom of the chat below newer messages and kept `queuedPromptFailedCount` / failure
//! cards latched.
//!
//! Now, when a session cleanly wakes/starts, switches to a working agent, or accepts a new message:
//! - Its consecutive wake-failure counter is reset.
//! - Recent wake-failed rows (< `STARTUP_SEND_WAKE_MAX_AGE_HOURS`) that are still relevant are
//!   automatically requeued once the session is healthy (capped per prompt so a flapping daemon can
//!   never loop).
//! - Stale automatic Ghostex reports or obsolete delivery notices (already recorded in the
//!   transcript, older than `STARTUP_SEND_WAKE_MAX_AGE_HOURS`, a stale quiet report, from a
//!   resolved/closed/deleted thread, or a delivery notice whose target prompt is no longer failed)
//!   are dropped cleanly instead of staying stranded at the bottom of the chat.
//! - Real user messages and non-automatic agent messages are NEVER dropped automatically; if
//!   recent (< 24 h) and wake-failed they are requeued (capped per prompt), and if older (> 24 h)
//!   they stay for manual Retry or Remove (and manual Retry refreshes their wake window).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use chrono::{DateTime, Duration, FixedOffset, SecondsFormat, Utc};
use rusqlite::Connection;

use crate::domain::DomainRepository;
use crate::server::AppState;
use crate::session_chat_queue::{
    delete_failed_prompt_in, has_failed_prompts_in, read_session_chat_queue_snapshot_with,
    requeue_failed_prompt_in, SessionChatQueuedPrompt, SESSION_CHAT_QUEUE_STATE_FAILED,
};
use crate::session_chat_send_wake::{
    forget_held_wake_failures, STARTUP_SEND_WAKE_MAX_AGE_HOURS, WAKE_BLOCKED_PREFIX,
    WAKE_REFUSED_PREFIX, WAKE_RETRIES_EXHAUSTED_PREFIX, WAKE_STALE_RETIRE_PREFIX,
};
use crate::storage::open_gxserver_database;

/// Maximum automatic wake-failure recoveries per prompt id within one gxserver process, so a
/// session that wakes and immediately crashes again can never loop forever.
const MAX_AUTO_WAKE_RECOVERIES_PER_PROMPT: u32 = 2;

/// Cap the in-memory recovery map so long-lived daemons do not grow unboundedly.
const MAX_TRACKED_RECOVERY_PROMPTS: usize = 2_000;

static AUTO_WAKE_RECOVERIES: LazyLock<Mutex<HashMap<String, u32>>> =
    LazyLock::new(Default::default);

/// Clears automatic-recovery tracking for a prompt the user explicitly retried.
pub(crate) fn forget_auto_recovery_count(prompt_id: &str) {
    if let Ok(mut map) = AUTO_WAKE_RECOVERIES.lock() {
        map.remove(prompt_id);
    }
}

fn claim_auto_recovery_slot(prompt_id: &str) -> bool {
    let mut map = AUTO_WAKE_RECOVERIES
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if map.len() >= MAX_TRACKED_RECOVERY_PROMPTS && !map.contains_key(prompt_id) {
        map.clear();
    }
    let count = map.entry(prompt_id.to_string()).or_insert(0);
    if *count >= MAX_AUTO_WAKE_RECOVERIES_PER_PROMPT {
        return false;
    }
    *count += 1;
    true
}

/// Whether `reason` came from a failed wake attempt (exhausted retries or blocked wake), where
/// bringing the session up later can resolve the failure.
pub(crate) fn is_wake_failure_reason(reason: &str) -> bool {
    [
        WAKE_RETRIES_EXHAUSTED_PREFIX,
        WAKE_BLOCKED_PREFIX,
        WAKE_REFUSED_PREFIX,
    ]
    .iter()
    .any(|prefix| reason.starts_with(prefix))
}

/// Whether `reason` came from retiring a held startup send because it waited over 24 hours.
pub(crate) fn is_stale_wake_retirement_reason(reason: &str) -> bool {
    reason.starts_with(WAKE_STALE_RETIRE_PREFIX)
}

/// The freshest timestamp on a waiting prompt: `max(created_at, updated_at)`.
///
/// Explicit user Retry (`update_prompt(..., retry: true)`) updates `updatedAt` while preserving
/// `createdAt` (for display and transcript lookback), so checking wake age against the fresher
/// timestamp gives a retried message a full 24-hour wake window instead of immediately re-failing
/// it as stale (`CDXC:SessionChat 2026-10-29 DECISION` in `session_chat_send_wake.rs`).
pub(crate) fn prompt_wake_freshness(
    prompt: &SessionChatQueuedPrompt,
) -> Option<DateTime<FixedOffset>> {
    let created = DateTime::parse_from_rfc3339(&prompt.created_at).ok();
    let updated = DateTime::parse_from_rfc3339(&prompt.updated_at).ok();
    match (created, updated) {
        (Some(c), Some(u)) => Some(c.max(u)),
        (Some(c), None) => Some(c),
        (None, Some(u)) => Some(u),
        (None, None) => None,
    }
}

/// Whether `text` is a Ghostex-generated automatic report or system/delivery notice (as opposed to
/// a message typed by the user or a direct agent-to-agent work prompt).
pub(crate) fn is_automatic_ghostex_report_or_notice(text: &str) -> bool {
    if ghostex_gx_chat_core::transcript::delivery_notice::parse_delivery_notice(text).is_some() {
        return true;
    }
    if ghostex_gx_chat_core::transcript::internal_wake::is_internal_coordinator_wake_text(text) {
        return true;
    }
    let body = crate::session_chat_queue_undelivered::agent_message_reply_to(text)
        .map(|(_, body)| body)
        .unwrap_or(text)
        .trim_start();
    body.starts_with("Ghostex thread report:") || body.starts_with("Ghostex thread note:")
}

/// What recovery chose for one wake-failed queue row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowAction {
    Requeue,
    Drop,
    KeepFailed,
}

/// Summary of what [`recover_wake_failed_prompts_on_session_ready_with_db`] changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WakeRecoveryOutcome {
    pub requeued: Vec<String>,
    pub dropped: Vec<String>,
}

impl WakeRecoveryOutcome {
    pub(crate) fn changed(&self) -> bool {
        !self.requeued.is_empty() || !self.dropped.is_empty()
    }
}

/// Called when a session cleanly wakes, starts, switches to a working agent, or accepts a new send.
/// Safe to call from blocking contexts; opens its own SQLite connection.
pub(crate) fn recover_wake_failed_prompts_on_session_ready(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> WakeRecoveryOutcome {
    forget_held_wake_failures(project_id, session_id);
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return WakeRecoveryOutcome::default();
    };
    recover_wake_failed_prompts_on_session_ready_with_db(state, &db, project_id, session_id)
}

/// Same as [`recover_wake_failed_prompts_on_session_ready`], reusing a caller's SQLite connection.
pub(crate) fn recover_wake_failed_prompts_on_session_ready_with_db(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> WakeRecoveryOutcome {
    forget_held_wake_failures(project_id, session_id);
    if !has_failed_prompts_in(db, project_id, session_id) {
        return WakeRecoveryOutcome::default();
    }
    let outcome = recover_wake_failed_prompts_in_db(
        db,
        &state.paths,
        state.metadata.server_id.as_str(),
        project_id,
        session_id,
        Utc::now(),
    );
    if !outcome.changed() {
        return outcome;
    }
    for prompt_id in &outcome.requeued {
        crate::session_chat_queue_undelivered::forget_delivery_notice_for_retry(
            state.metadata.server_id.as_str(),
            project_id,
            session_id,
            prompt_id,
        );
    }
    let settled_ids: Vec<String> = outcome
        .requeued
        .iter()
        .chain(outcome.dropped.iter())
        .cloned()
        .collect();
    crate::session_chat_send_failure::clear_send_failure_for_prompts_with_db(
        state,
        db,
        project_id,
        session_id,
        &settled_ids,
    );
    crate::session_chat_send_diagnostics::record_send_recovery(
        state,
        "sessionChatWakeRecoveredPrompts",
        project_id,
        session_id,
        &format!(
            "Session became ready: requeued {} wake-failed row(s), dropped {} stale automatic row(s).",
            outcome.requeued.len(),
            outcome.dropped.len()
        ),
        &[],
    );
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        state, project_id, session_id,
    );
    outcome
}

/// Pure DB-level recovery pass, separated so unit tests can drive exact timestamps and states.
pub(crate) fn recover_wake_failed_prompts_in_db(
    db: &Connection,
    paths: &crate::paths::GxserverPaths,
    server_id: &str,
    project_id: &str,
    session_id: &str,
    now: DateTime<Utc>,
) -> WakeRecoveryOutcome {
    let snapshot = read_session_chat_queue_snapshot_with(db, project_id, session_id);
    let repository = DomainRepository::new(db, server_id);
    let session = repository
        .get_session(project_id, session_id)
        .ok()
        .flatten();
    let cutoff = now - Duration::hours(STARTUP_SEND_WAKE_MAX_AGE_HOURS);
    let now_iso = now.to_rfc3339_opts(SecondsFormat::Millis, true);
    let mut outcome = WakeRecoveryOutcome::default();

    for prompt in &snapshot.queue {
        if prompt.state != SESSION_CHAT_QUEUE_STATE_FAILED {
            continue;
        }
        // Queued suggestions have their own lifecycle.
        if !prompt.suggestions.is_empty() {
            continue;
        }
        let reason = prompt.error_message.as_deref().unwrap_or_default();
        let wake_failed = is_wake_failure_reason(reason);
        let stale_retired = is_stale_wake_retirement_reason(reason);
        if !wake_failed && !stale_retired {
            continue;
        }
        let action = decide_row_action(
            db,
            &repository,
            server_id,
            session.as_ref(),
            prompt,
            wake_failed,
            cutoff,
            &now_iso,
        );
        match action {
            RowAction::Requeue => {
                if !claim_auto_recovery_slot(&prompt.id) {
                    continue;
                }
                if requeue_failed_prompt_in(db, project_id, session_id, &prompt.id).unwrap_or(false)
                {
                    outcome.requeued.push(prompt.id.clone());
                }
            }
            RowAction::Drop => {
                if delete_failed_prompt_in(db, project_id, session_id, &prompt.id).unwrap_or(false)
                {
                    crate::session_chat_queue_attachments::remove(paths, &prompt.id);
                    outcome.dropped.push(prompt.id.clone());
                }
            }
            RowAction::KeepFailed => {}
        }
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
fn decide_row_action(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    session: Option<&serde_json::Value>,
    prompt: &SessionChatQueuedPrompt,
    wake_failed: bool,
    cutoff: DateTime<Utc>,
    now_iso: &str,
) -> RowAction {
    let young_enough =
        DateTime::parse_from_rfc3339(&prompt.created_at).is_ok_and(|created| created >= cutoff);

    if !is_automatic_ghostex_report_or_notice(&prompt.text) {
        // Real user messages and direct agent messages are NEVER dropped automatically — not even
        // by a transcript substring check, which can false-match short prompts like "fix it".
        return if wake_failed && young_enough {
            RowAction::Requeue
        } else {
            RowAction::KeepFailed
        };
    }

    // If the session's transcript already recorded this automatic report or notice, drop it.
    if let (Some(session), Ok(created)) =
        (session, DateTime::parse_from_rfc3339(&prompt.created_at))
    {
        let needles = crate::coordinators::delivery_needles(&prompt.text);
        if !needles.is_empty()
            && crate::coordinators::transcript_records_message(
                session,
                &needles,
                created.timestamp_millis(),
                &mut Default::default(),
            ) == Some(true)
        {
            return RowAction::Drop;
        }
    }

    // Automatic Ghostex delivery notice (`<ghostex-delivery-notice>` or legacy).
    if let Some(notice) =
        ghostex_gx_chat_core::transcript::delivery_notice::parse_delivery_notice(&prompt.text)
    {
        if !wake_failed || !young_enough {
            return RowAction::Drop;
        }
        if delivery_notice_is_obsolete(db, repository, server_id, &notice) {
            return RowAction::Drop;
        }
        return RowAction::Requeue;
    }

    // Automatic thread report, thread note, or internal coordinator wake.
    if !wake_failed || !young_enough {
        return RowAction::Drop;
    }
    // Several threads' updates in one message: one thread that is done says nothing about the others.
    if prompt.text.starts_with(BATCHED_UPDATES_START) {
        return RowAction::Requeue;
    }
    if let Some(report) = crate::coordinators::parse_quiet_report(&prompt.text) {
        if let Some((thread_project, thread_session)) =
            crate::coordinators::local_thread_of(&report.thread_ref, server_id)
        {
            let thread = crate::coordinators::read_thread(db, &thread_project, &thread_session)
                .ok()
                .flatten();
            let thread_row = repository
                .get_session(&thread_project, &thread_session)
                .ok()
                .flatten();
            if crate::coordinators::quiet_report_stale_reason(
                &report,
                thread.as_ref(),
                thread_row.as_ref(),
                now_iso,
            )
            .is_some()
            {
                return RowAction::Drop;
            }
        }
    }
    if let Some((reply_to, _)) =
        crate::session_chat_queue_undelivered::agent_message_reply_to(&prompt.text)
    {
        if let Some((sender_project, sender_session)) =
            crate::coordinators::local_thread_of(reply_to, server_id)
        {
            let sender_resolved =
                crate::coordinators::read_thread(db, &sender_project, &sender_session)
                    .ok()
                    .flatten()
                    .is_some_and(|thread| thread.is_resolved());
            let sender_gone_or_closed = match repository
                .get_session(&sender_project, &sender_session)
                .ok()
                .flatten()
            {
                None => true,
                Some(row) => row.get("lifecycleState").and_then(|v| v.as_str()) == Some("stopped"),
            };
            if sender_resolved || sender_gone_or_closed {
                return RowAction::Drop;
            }
        }
    }
    RowAction::Requeue
}

/// How a message that holds several threads' updates starts (coordinator_runtime/post_compaction.rs).
pub(crate) const BATCHED_UPDATES_START: &str = "Ghostex batched ";

/// Whether a `<ghostex-delivery-notice>` no longer refers to a live failed prompt on this server.
fn delivery_notice_is_obsolete(
    db: &Connection,
    repository: &DomainRepository<'_>,
    server_id: &str,
    notice: &ghostex_gx_chat_core::transcript::delivery_notice::DeliveryNotice,
) -> bool {
    let Some((target_project, target_session)) =
        crate::coordinators::local_thread_of(&notice.target, server_id)
    else {
        return false;
    };
    let target_gone_or_closed = match repository
        .get_session(&target_project, &target_session)
        .ok()
        .flatten()
    {
        None => true,
        Some(row) => row.get("lifecycleState").and_then(|v| v.as_str()) == Some("stopped"),
    };
    if target_gone_or_closed {
        return true;
    }
    if crate::coordinators::read_thread(db, &target_project, &target_session)
        .ok()
        .flatten()
        .is_some_and(|thread| thread.is_resolved())
    {
        return true;
    }
    if notice.prompt_ids.is_empty() {
        return false;
    }
    let target_queue = read_session_chat_queue_snapshot_with(db, &target_project, &target_session);
    !notice.prompt_ids.iter().any(|id| {
        target_queue
            .queue
            .iter()
            .any(|row| row.id == *id && row.state == SESSION_CHAT_QUEUE_STATE_FAILED)
    })
}

/// Whether a `/api/wakeSession` or `/api/startSessionProvider` result indicates the session woke
/// cleanly (not blocked on a missing folder, hub refusal, or immediate ACP startup error).
pub(crate) fn wake_result_succeeded_cleanly(
    result: &serde_json::Value,
    project_id: &str,
    session_id: &str,
) -> bool {
    result.pointer("/attach/restoreBlocked").is_none()
        && result.get("hubRefusal").is_none()
        && result.pointer("/attach/hubRefusal").is_none()
        && crate::acp::startup_error::get(project_id, session_id).is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::DomainRepository;
    use crate::paths::{get_gxserver_paths, GxserverPaths};
    use crate::storage::open_gxserver_database;
    use serde_json::json;

    struct TestEnv {
        _dir: tempfile::TempDir,
        paths: GxserverPaths,
        db: crate::storage::GxserverDatabase,
        project_id: String,
        coord_id: String,
        thread_id: String,
    }

    fn test_env() -> TestEnv {
        let dir = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(dir.path().to_path_buf()));
        crate::storage::initialize_gxserver_storage(&paths).unwrap();
        let db = open_gxserver_database(&paths).unwrap();
        let repo = DomainRepository::new(&db, "S1u");
        let project = repo
            .create_project(
                json!({
                    "name": "Proj",
                    "path": dir.path().to_string_lossy(),
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        let project_id = project["projectId"].as_str().unwrap().to_string();
        let coord = repo
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "title": "Coordinator",
                    "lifecycleState": "running",
                    "agentId": "antigravity",
                })
                .as_object()
                .unwrap(),
                true,
            )
            .unwrap();
        let coord_id = coord["sessionId"].as_str().unwrap().to_string();
        let thread = repo
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "title": "Worker",
                    "lifecycleState": "running",
                    "agentId": "claude",
                })
                .as_object()
                .unwrap(),
                true,
            )
            .unwrap();
        let thread_id = thread["sessionId"].as_str().unwrap().to_string();
        TestEnv {
            _dir: dir,
            paths,
            db,
            project_id,
            coord_id,
            thread_id,
        }
    }

    fn insert_failed(
        env: &TestEnv,
        prompt_id: &str,
        session_id: &str,
        text: &str,
        error: &str,
        created_at: &str,
    ) {
        env.db
            .execute(
                "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, errorMessage, createdAt, updatedAt, startupSend, version, paused) VALUES (?1, ?2, ?3, 0, ?4, 'failed', ?5, ?6, ?6, 1, 1, 0)",
                rusqlite::params![prompt_id, env.project_id, session_id, text, error, created_at],
            )
            .unwrap();
    }

    #[test]
    fn recent_wake_failed_thread_report_is_requeued_when_session_recovers() {
        let env = test_env();
        let now = Utc::now();
        let thirty_min_ago = (now - Duration::minutes(30)).to_rfc3339();
        let report = format!(
            "Message from another agent\nAgent: Claude\nSession: Worker\nReply to: S1u:{}:{}\n\nGhostex thread report: finished its turn. Its final message:\n\nDone.",
            env.project_id, env.thread_id
        );
        insert_failed(
            &env,
            "Qrec_recent_report",
            &env.coord_id,
            &report,
            "The session could not be started after 5 tries: account ST unavailable",
            &thirty_min_ago,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert_eq!(outcome.requeued, vec!["Qrec_recent_report"]);
        assert!(outcome.dropped.is_empty());

        let snapshot =
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.coord_id);
        assert_eq!(snapshot.queue.len(), 1);
        assert_eq!(snapshot.queue[0].state, "queued");
        assert_eq!(snapshot.queue[0].error_message, None);
    }

    #[test]
    fn stale_over_24h_wake_failed_thread_report_is_dropped_not_stranded() {
        let env = test_env();
        let now = Utc::now();
        let older = (now - Duration::hours(25)).to_rfc3339();
        let report = format!(
            "Message from another agent\nAgent: Claude\nSession: Worker\nReply to: S1u:{}:{}\n\nGhostex thread report: finished its turn. Its final message:\n\nAPI Error.",
            env.project_id, env.thread_id
        );
        insert_failed(
            &env,
            "Qrec_stale_report",
            &env.coord_id,
            &report,
            "The session could not be started after 5 tries: account ST unavailable",
            &older,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert!(outcome.requeued.is_empty());
        assert_eq!(outcome.dropped, vec!["Qrec_stale_report"]);
        assert!(
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.coord_id)
                .queue
                .is_empty()
        );
    }

    /// Two workers' updates in one message: the last one being closed since says nothing about the first.
    #[test]
    fn wake_failed_batch_outlives_one_closed_thread() {
        let env = test_env();
        let now = Utc::now();
        let recent = (now - Duration::minutes(10)).to_rfc3339();
        env.db
            .execute(
                "UPDATE sessions SET lifecycleState = 'stopped' WHERE projectId = ?1 AND sessionId = ?2",
                rusqlite::params![env.project_id, env.thread_id],
            )
            .unwrap();
        let update = |session: &str, words: &str| {
            format!(
                "Message from another agent\nAgent: Claude\nSession: Worker\nReply to: S1u:{}:{session}\n\nGhostex thread report: finished its turn. Its final message:\n\n{words}",
                env.project_id
            )
        };
        let batch = format!(
            "{BATCHED_UPDATES_START}2 thread updates:\n\n--- Update 1 of 2 ---\n{}\n\n--- Update 2 of 2 ---\n{}",
            update("Gother", "The first is done."),
            update(&env.thread_id, "The second is done."),
        );
        insert_failed(
            &env,
            "Qrec_batch",
            &env.coord_id,
            &batch,
            "The session could not be started after 5 tries: account ST unavailable",
            &recent,
        );
        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert_eq!(outcome.requeued, vec!["Qrec_batch"]);
        assert!(outcome.dropped.is_empty());
    }

    #[test]
    fn wake_failed_report_from_closed_thread_is_dropped() {
        let env = test_env();
        let now = Utc::now();
        let recent = (now - Duration::minutes(10)).to_rfc3339();
        env.db
            .execute(
                "UPDATE sessions SET lifecycleState = 'stopped' WHERE projectId = ?1 AND sessionId = ?2",
                rusqlite::params![env.project_id, env.thread_id],
            )
            .unwrap();
        let report = format!(
            "Message from another agent\nAgent: Claude\nSession: Worker\nReply to: S1u:{}:{}\n\nGhostex thread report: finished its turn. Its final message:\n\nDone.",
            env.project_id, env.thread_id
        );
        insert_failed(
            &env,
            "Qrec_closed_thread_report",
            &env.coord_id,
            &report,
            "The session could not be started after 5 tries: account ST unavailable",
            &recent,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert_eq!(outcome.dropped, vec!["Qrec_closed_thread_report"]);
        assert!(
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.coord_id)
                .queue
                .is_empty()
        );
    }

    #[test]
    fn real_user_message_requeues_when_recent_and_is_never_dropped_when_old() {
        let env = test_env();
        let now = Utc::now();
        let recent = (now - Duration::minutes(20)).to_rfc3339();
        let old = (now - Duration::hours(30)).to_rfc3339();
        insert_failed(
            &env,
            "Qrec_user_recent",
            &env.coord_id,
            "Please ship the build",
            "The session could not be started after 5 tries: daemon failed",
            &recent,
        );
        insert_failed(
            &env,
            "Qrec_user_old",
            &env.coord_id,
            "Old user prompt from yesterday",
            "The session could not be started after 5 tries: daemon failed",
            &old,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert_eq!(outcome.requeued, vec!["Qrec_user_recent"]);
        assert!(outcome.dropped.is_empty());

        let snapshot =
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.coord_id);
        let recent_row = snapshot
            .queue
            .iter()
            .find(|r| r.id == "Qrec_user_recent")
            .unwrap();
        let old_row = snapshot
            .queue
            .iter()
            .find(|r| r.id == "Qrec_user_old")
            .unwrap();
        assert_eq!(recent_row.state, "queued");
        assert_eq!(old_row.state, "failed");
    }

    #[test]
    fn non_wake_failure_is_left_untouched() {
        let env = test_env();
        let now = Utc::now();
        let recent = (now - Duration::minutes(5)).to_rfc3339();
        let report = format!(
            "Message from another agent\nAgent: Claude\nSession: Worker\nReply to: S1u:{}:{}\n\nGhostex thread report: finished its turn.",
            env.project_id, env.thread_id
        );
        insert_failed(
            &env,
            "Qrec_non_wake",
            &env.coord_id,
            &report,
            "The agent refused your message.",
            &recent,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert!(!outcome.changed());
        assert_eq!(
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.coord_id).queue[0]
                .state,
            "failed"
        );
    }

    #[test]
    fn auto_recovery_cap_prevents_infinite_retry_loops() {
        let env = test_env();
        let now = Utc::now();
        let recent = (now - Duration::minutes(5)).to_rfc3339();
        let id = format!("Qrec_cap_{}", uuid::Uuid::new_v4());
        insert_failed(
            &env,
            &id,
            &env.coord_id,
            "Run checks",
            "The session could not be started after 5 tries: daemon failed",
            &recent,
        );

        for attempt in 0..MAX_AUTO_WAKE_RECOVERIES_PER_PROMPT {
            let outcome = recover_wake_failed_prompts_in_db(
                &env.db,
                &env.paths,
                "S1u",
                &env.project_id,
                &env.coord_id,
                now,
            );
            assert_eq!(outcome.requeued, vec![id.clone()], "attempt {attempt}");
            // Simulate waking and failing again.
            env.db
                .execute(
                    "UPDATE session_chat_queued_prompts SET state = 'failed', errorMessage = 'The session could not be started after 5 tries: daemon failed' WHERE promptId = ?1",
                    rusqlite::params![id],
                )
                .unwrap();
        }
        // Past the cap, it stays failed until the user manually retries.
        let capped = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert!(!capped.changed());

        // Manual retry resets the cap.
        forget_auto_recovery_count(&id);
        let after_reset = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert_eq!(after_reset.requeued, vec![id]);
    }

    #[test]
    fn obsolete_delivery_notice_is_dropped_when_target_prompt_is_no_longer_failed() {
        let env = test_env();
        let now = Utc::now();
        let recent = (now - Duration::minutes(15)).to_rfc3339();
        let target_ref = format!("S1u:{}:{}", env.project_id, env.coord_id);
        let notice = ghostex_gx_chat_core::transcript::delivery_notice::format_delivery_notice(
            &target_ref,
            "Coordinator",
            1,
            "The session could not be started after 5 tries",
            "Ghostex thread report: finished its turn.",
            &["Qfee_gone".to_string()],
        );
        insert_failed(
            &env,
            "Qrec_delivery_notice",
            &env.thread_id,
            &notice,
            "The session could not be started after 5 tries: account MS unavailable",
            &recent,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.thread_id,
            now,
        );
        assert_eq!(outcome.dropped, vec!["Qrec_delivery_notice"]);
        assert!(
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.thread_id)
                .queue
                .is_empty()
        );
    }

    #[test]
    fn short_user_message_is_never_dropped_on_transcript_substring_match() {
        let env = test_env();
        let now = Utc::now();
        let old = (now - Duration::hours(30)).to_rfc3339();
        let later = (now - Duration::hours(1)).to_rfc3339();
        let transcript = env._dir.path().join("claude-transcript.jsonl");
        std::fs::write(
            &transcript,
            format!(
                "{}\n",
                json!({
                    "type": "user",
                    "timestamp": later,
                    "message": { "role": "user", "content": "please fix it in bar.rs" }
                })
            ),
        )
        .unwrap();
        env.db
            .execute(
                "UPDATE sessions SET agentId = 'claude', runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), '$.agentSessionPath', ?3, '$.agentName', 'claude') WHERE projectId = ?1 AND sessionId = ?2",
                rusqlite::params![
                    env.project_id,
                    env.coord_id,
                    transcript.to_string_lossy().as_ref()
                ],
            )
            .unwrap();
        insert_failed(
            &env,
            "Qrec_short_user",
            &env.coord_id,
            "fix it",
            "The session could not be started after 5 tries: daemon failed",
            &old,
        );

        let outcome = recover_wake_failed_prompts_in_db(
            &env.db,
            &env.paths,
            "S1u",
            &env.project_id,
            &env.coord_id,
            now,
        );
        assert!(outcome.dropped.is_empty(), "must never drop user prompt");
        assert!(outcome.requeued.is_empty());
        let snapshot =
            read_session_chat_queue_snapshot_with(&env.db, &env.project_id, &env.coord_id);
        assert_eq!(snapshot.queue.len(), 1);
        assert_eq!(snapshot.queue[0].id, "Qrec_short_user");
        assert_eq!(snapshot.queue[0].state, "failed");
    }
}
