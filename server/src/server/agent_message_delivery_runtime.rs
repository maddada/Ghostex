//! The delivery watch: settles each message `ghostex agents send` left waiting against its
//! recipient, and republishes the sender's chat when one settles. See the CDXC:SessionChat
//! 2026-10-14 note in server/src/agent_message_deliveries.rs.
//!
//! CDXC:SessionChat 2026-10-14 WHY:
//! "Not sent" follows the rule the orchestrator's "did not reach it" report uses (coordinator_runtime/pending_message.rs `pending_delivery`, the same constants): only once the message is a minute old and the recipient has sat idle without it for twenty seconds, never while it works, waits on a question or holds the message in its queue, and never before its transcript can be read. A queue row that failed is Not sent with that row's reason.
//! SEE-ALSO: server/src/server/coordinator_runtime/ (the orchestrator's report), server/src/coordinators/delivery.rs (the transcript match).

use super::*;

use crate::agent_message_deliveries::{
    expire_unwatched_sends, load_settled_deliveries, settle_send, waiting_sends, WatchedSend,
    DELIVERY_DELIVERED, DELIVERY_FAILED, DELIVERY_UNTRACKED,
};
use crate::coordinators::{
    self, classify_thread_session, DeliveryScanCursor, PendingDeliveryCheck, SessionKey,
    ThreadProgress, ThreadState,
};

use super::coordinator_runtime::{
    republish_session_chat, UNDELIVERED_IDLE_MS, UNDELIVERED_MIN_AGE_MS,
};

const TICK: Duration = Duration::from_secs(3);
/// How often one waiting send's recipient transcript is read.
const CHECK_EVERY_MS: i64 = 4_000;
/// Maximum age after send (or after release from a queue / `--with-next` hold) to keep polling an
/// unqueued delivery watch before expiring it as `untracked`. Active deliveries held by
/// `--with-next` or sitting in `session_chat_queue` remain watched up to `WATCH_FOR_MS` (24h).
const MAX_UNQUEUED_WATCH_AGE_MS: i64 = 2 * 60 * 60 * 1_000;

const SESSION_REMOVED: &str = "The session was removed before it took the message.";
const WENT_IDLE: &str =
    "Its transcript does not show the message, and it went idle without taking it.";
const QUEUE_FAILED: &str = "Ghostex could not type the message into the session.";

#[derive(Default)]
struct WatchMemory {
    checked_at: HashMap<(SessionKey, String), i64>,
    /// Since when the recipient has been idle without the message.
    idle_since: HashMap<(SessionKey, String), i64>,
    /// Per-send forward progress cursor so waiting sends only inspect newly appended bytes.
    scan_cursors: HashMap<(SessionKey, String), DeliveryScanCursor>,
    /// Each recipient's transcript file, resolved once.
    transcript_paths: HashMap<SessionKey, coordinators::ThreadTranscriptPath>,
}

pub(crate) fn start_agent_message_delivery_runtime(state: Arc<AppState>) {
    let memory = Arc::new(Mutex::new(WatchMemory::default()));
    let remote_permits = Arc::new(tokio::sync::Semaphore::new(4));
    let mut shutdown = state.shutdown_tx.subscribe();
    tokio::spawn(async move {
        let loading = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = open_gxserver_database(&loading.paths) {
                load_settled_deliveries(&db);
            }
        })
        .await;
        let mut clock = crate::ticks::steady_interval(TICK);
        loop {
            tokio::select! {
                _ = shutdown.recv() => break,
                _ = clock.tick() => {}
            }
            let ticking = state.clone();
            let ticking_memory = memory.clone();
            let (senders, remote_notices) =
                tokio::task::spawn_blocking(move || tick(&ticking, &ticking_memory))
                    .await
                    .unwrap_or_default();
            for (project_id, session_id) in senders {
                republish_session_chat(&state, &project_id, &session_id);
            }
            for (server_id, project_id, session_id, notice) in remote_notices {
                let permits = remote_permits.clone();
                tokio::spawn(async move {
                    let Ok(_permit) = permits.acquire_owned().await else {
                        return;
                    };
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Some(computer) = crate::connected_computers::find(&server_id) {
                            let _ = super::coordinator_remote_runtime::remote_rpc(
                                &computer,
                                "/api/sendSessionChatMessage",
                                json!({
                                    "projectId": project_id, "sessionId": session_id,
                                    "text": notice, "withNext": true,
                                }),
                            );
                        }
                    })
                    .await;
                });
            }
        }
    });
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// One pass over the waiting sends; returns the senders whose chat must be republished and remote
/// `--with-next` notices to deliver off the tick loop so sleeping computers do not stall local
/// delivery tracking.
fn tick(
    state: &AppState,
    memory: &Mutex<WatchMemory>,
) -> (Vec<SessionKey>, Vec<(String, String, String, String)>) {
    let Ok(db) = open_gxserver_database(&state.paths) else {
        return (Vec::new(), Vec::new());
    };
    let mut republish = expire_unwatched_sends(&db);
    // What `--with-next` held for a session that was closed is dropped, and each sender told
    // (session_chat_send/with_next.rs).
    let (senders, remote) = crate::session_chat_send::settle_held_for_closed_sessions(
        &db,
        state.metadata.server_id.as_str(),
    );
    for sender in senders {
        if !republish.contains(&sender) {
            republish.push(sender);
        }
    }
    let remote_notices: Vec<(String, String, String, String)> = remote
        .into_iter()
        .map(|notice| {
            (
                notice.server_id,
                notice.sender.0,
                notice.sender.1,
                notice.notice,
            )
        })
        .collect();
    let sends = waiting_sends(&db);
    let Ok(mut memory) = memory.lock() else {
        return (republish, remote_notices);
    };
    let watched: HashSet<(SessionKey, String)> = sends.iter().map(WatchedSend::key).collect();
    memory.checked_at.retain(|key, _| watched.contains(key));
    memory.idle_since.retain(|key, _| watched.contains(key));
    memory.scan_cursors.retain(|key, _| watched.contains(key));
    let recipients: HashSet<&SessionKey> = sends.iter().map(|send| &send.recipient).collect();
    memory
        .transcript_paths
        .retain(|key, _| recipients.contains(key));
    if sends.is_empty() {
        return (republish, remote_notices);
    }
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let now = now_ms();
    let now_iso = crate::presentation::now_iso();

    // Group due sends by recipient so one session lookup, one queue snapshot, and one transcript
    // pass serve every waiting send targeting that recipient.
    let mut group_index: HashMap<SessionKey, usize> = HashMap::new();
    let mut grouped: Vec<(SessionKey, Vec<&WatchedSend>)> = Vec::new();
    for send in &sends {
        let key = send.key();
        if memory
            .checked_at
            .get(&key)
            .is_some_and(|checked| now - checked < CHECK_EVERY_MS)
        {
            continue;
        }
        memory.checked_at.insert(key, now);
        if let Some(&idx) = group_index.get(&send.recipient) {
            grouped[idx].1.push(send);
        } else {
            let idx = grouped.len();
            group_index.insert(send.recipient.clone(), idx);
            grouped.push((send.recipient.clone(), vec![send]));
        }
    }

    for (recipient, group) in grouped {
        let Some(session) = repository
            .get_session(&recipient.0, &recipient.1)
            .ok()
            .flatten()
        else {
            for send in group {
                settle_watched_send(
                    &db,
                    &mut memory,
                    &mut republish,
                    send,
                    DELIVERY_FAILED,
                    Some(SESSION_REMOVED),
                );
            }
            continue;
        };

        let queue = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db,
            &recipient.0,
            &recipient.1,
        );
        let normalized_queue: Vec<(String, &crate::session_chat_queue::SessionChatQueuedPrompt)> =
            queue
                .queue
                .iter()
                .map(|row| (coordinators::normalize_delivery_text(&row.text), row))
                .collect();

        enum QueueMatch {
            None,
            Queued,
            Failed(String),
        }

        // Only `--with-next` holds match by exact `sendRequestId`, so they can safely skip
        // transcript I/O while held. Queue rows carry no `sendRequestId` (only text), and a send
        // released from a queue or hold after `MAX_UNQUEUED_WATCH_AGE_MS` may already be recorded
        // in the transcript, so every non-held send runs the batched transcript check first
        // (unchanged transcripts cost one `stat` via `DeliveryScanCursor`).
        let mut need_transcript: Vec<(&WatchedSend, QueueMatch)> = Vec::new();
        for send in group {
            let key = send.key();
            // Held by `--with-next` for the recipient's next message: on its way, however long the
            // recipient sits idle (a closed recipient's are settled by
            // `settle_held_for_closed_sessions`).
            if crate::session_chat_send::is_held_with_next(
                &db,
                &send.recipient,
                &send.send_request_id,
            ) {
                memory.idle_since.remove(&key);
                continue;
            }
            if send.needles.is_empty() {
                memory.idle_since.remove(&key);
                continue;
            }
            let queue_match = if let Some((_, row)) = normalized_queue
                .iter()
                .find(|(normalized, _)| coordinators::holds_message(normalized, &send.needles))
            {
                if row.state == crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_FAILED {
                    let reason = row
                        .error_message
                        .as_deref()
                        .map(str::trim)
                        .filter(|reason| !reason.is_empty())
                        .unwrap_or(QUEUE_FAILED);
                    QueueMatch::Failed(reason.to_string())
                } else {
                    QueueMatch::Queued
                }
            } else {
                QueueMatch::None
            };
            need_transcript.push((send, queue_match));
        }

        if need_transcript.is_empty() {
            continue;
        }

        let mut path = memory
            .transcript_paths
            .remove(&recipient)
            .unwrap_or_default();
        let mut cursors: Vec<DeliveryScanCursor> = need_transcript
            .iter()
            .map(|(send, _)| memory.scan_cursors.remove(&send.key()).unwrap_or_default())
            .collect();
        let batch = {
            let mut checks: Vec<PendingDeliveryCheck<'_>> = need_transcript
                .iter()
                .zip(cursors.iter_mut())
                .map(|((send, _), cursor)| PendingDeliveryCheck {
                    needles: &send.needles,
                    since_ms: send.sent_at_ms,
                    cursor,
                })
                .collect();
            coordinators::transcript_records_messages_batch(&session, &mut path, &mut checks)
        };
        memory.transcript_paths.insert(recipient.clone(), path);

        let Some(recorded_flags) = batch else {
            // No transcript to judge by yet: a missing message cannot be told from a slow agent,
            // except an unqueued watch that has passed `MAX_UNQUEUED_WATCH_AGE_MS` since it was
            // sent (or released from a queue / `--with-next` hold).
            for ((send, queue_match), cursor) in need_transcript.into_iter().zip(cursors) {
                let key = send.key();
                memory.idle_since.remove(&key);
                let unqueued_since_ms = send.updated_at_ms.max(send.sent_at_ms);
                let past_unqueued_cap = now - unqueued_since_ms >= MAX_UNQUEUED_WATCH_AGE_MS;
                match queue_match {
                    QueueMatch::Queued => {
                        memory.scan_cursors.insert(key, cursor);
                    }
                    QueueMatch::Failed(reason) if past_unqueued_cap => {
                        settle_watched_send(
                            &db,
                            &mut memory,
                            &mut republish,
                            send,
                            DELIVERY_FAILED,
                            Some(&reason),
                        );
                    }
                    QueueMatch::None if past_unqueued_cap => {
                        settle_watched_send(
                            &db,
                            &mut memory,
                            &mut republish,
                            send,
                            DELIVERY_UNTRACKED,
                            None,
                        );
                    }
                    QueueMatch::Failed(_) | QueueMatch::None => {
                        memory.scan_cursors.insert(key, cursor);
                    }
                }
            }
            continue;
        };

        let as_run = ThreadProgress {
            resolved: false,
            has_run: true,
        };
        let recipient_busy = matches!(
            classify_thread_session(Some(&session), as_run, &now_iso, false),
            ThreadState::Working | ThreadState::Waiting
        );
        for (((send, queue_match), cursor), recorded) in
            need_transcript.into_iter().zip(cursors).zip(recorded_flags)
        {
            if recorded {
                settle_watched_send(
                    &db,
                    &mut memory,
                    &mut republish,
                    send,
                    DELIVERY_DELIVERED,
                    None,
                );
                continue;
            }
            let key = send.key();
            match queue_match {
                QueueMatch::Queued => {
                    // Still queued or actively being typed; wait without marking idle or enforcing
                    // the unqueued watch cap.
                    memory.idle_since.remove(&key);
                    memory.scan_cursors.insert(key, cursor);
                    continue;
                }
                QueueMatch::Failed(reason) => {
                    settle_watched_send(
                        &db,
                        &mut memory,
                        &mut republish,
                        send,
                        DELIVERY_FAILED,
                        Some(&reason),
                    );
                    continue;
                }
                QueueMatch::None => {}
            }
            let unqueued_since_ms = send.updated_at_ms.max(send.sent_at_ms);
            if now - unqueued_since_ms >= MAX_UNQUEUED_WATCH_AGE_MS {
                settle_watched_send(
                    &db,
                    &mut memory,
                    &mut republish,
                    send,
                    DELIVERY_UNTRACKED,
                    None,
                );
                continue;
            }
            if recipient_busy {
                memory.idle_since.remove(&key);
                memory.scan_cursors.insert(key, cursor);
                continue;
            }
            let idle_since = *memory.idle_since.entry(key.clone()).or_insert(now);
            if now - unqueued_since_ms < UNDELIVERED_MIN_AGE_MS
                || now - idle_since < UNDELIVERED_IDLE_MS
            {
                memory.scan_cursors.insert(key, cursor);
                continue;
            }
            settle_watched_send(
                &db,
                &mut memory,
                &mut republish,
                send,
                DELIVERY_FAILED,
                Some(WENT_IDLE),
            );
        }
    }
    (republish, remote_notices)
}

fn settle_watched_send(
    db: &rusqlite::Connection,
    memory: &mut WatchMemory,
    republish: &mut Vec<SessionKey>,
    send: &WatchedSend,
    state_name: &str,
    failure: Option<&str>,
) {
    let key = send.key();
    memory.idle_since.remove(&key);
    memory.scan_cursors.remove(&key);
    if settle_send(db, send, state_name, failure) && !republish.contains(&send.sender) {
        republish.push(send.sender.clone());
    }
}
