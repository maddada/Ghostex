//! Messages in a chat's queue: which ones wait, which ones go, and in what order after gxserver
//! stopped in the middle of a delivery.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::{all_taken, nothing_taken};
use super::*;
use std::time::Duration;

/// A message as the queue keeps it.
fn row(chat: &Chat, at: i64, text: &str, state: &str) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let now = chrono::Utc::now().to_rfc3339();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused) VALUES (?1,?2,?3,?4,?5,?6,?7,?7,0,1,0)",
            rusqlite::params![id, chat.project, chat.session, at, text, state, now],
        )
        .unwrap();
    id
}

/// gxserver stopped while the first message was going out; one more waits behind it.
fn cut_off(chat: &Chat, first: &str, second: &str) {
    use crate::session_chat_send_requests::{begin, SendRequestKey};
    let id = row(chat, 0, first, "sending");
    let key = SendRequestKey::new(&chat.project, &chat.session, &format!("queuedPrompt:{id}"));
    let needles = crate::coordinators::delivery_needles(first);
    drop(begin(&chat.state.paths, &key, "queuedPromptDelivery", &needles).unwrap());
    row(chat, 1, second, "queued");
}

/// gxserver is back, and the user presses Retry on what it marked Not sent.
fn restarted(chat: &Chat) {
    let paths = &chat.state.paths;
    crate::session_chat_queue::recover_session_chat_queue_after_restart(paths).unwrap();
    for row in chat.waiting().iter().filter(|row| row.state == "failed") {
        let params = json!({ "projectId": chat.project, "sessionId": chat.session,
            "promptId": row.id, "retry": true });
        crate::session_chat_queue::handle_session_chat_queue_endpoint(
            paths,
            chat.state.metadata.server_id.as_str(),
            "/api/updateSessionChatQueuedPrompt",
            params.as_object().unwrap(),
        )
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_the_agent_got_before_a_restart_is_not_sent_again() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    cut_off(&chat, "Refactor the parser", "Now commit it");
    chat.write_row(json!({ "type": "user",
        "message": { "role": "user", "content": "Refactor the parser" } }));
    chat.answers();
    restarted(&chat);
    let _queue = chat.runs_queue();
    all_taken(&host, &["Now commit it"]).await;
    assert!(chat.waiting().is_empty());
}

/// A reply from Recent: gxserver stopped right after its queue row went in, and the chat asks again.
#[tokio::test(flavor = "multi_thread")]
async fn a_reply_that_is_in_line_is_known_as_sent_after_a_restart() {
    use crate::session_chat_queue::{enqueue_session_chat_prompt, with_write_tx};
    use crate::session_chat_send_requests::{begin, Begin, SendRequestKey};
    let chat = Chat::new("claude", json!({}));
    let paths = &chat.state.paths;
    let db = crate::storage::open_gxserver_database(paths).unwrap();
    let key = SendRequestKey::new(&chat.project, &chat.session, "reply-1");
    let again = || begin(paths, &key, "/api/coordinatorBoard", &[]).unwrap();
    let Begin::Send(attempt) = again() else {
        panic!("a new reply goes out")
    };
    with_write_tx(&db, |db| {
        let row = enqueue_session_chat_prompt(db, &chat.project, &chat.session, "fix this", false)?;
        attempt.sent_with(db, &json!({ "queuedPromptId": row.id }))
    })
    .unwrap();
    drop(attempt);
    let Begin::Sent(answer) = again() else {
        panic!("its row is in line, so it was sent")
    };
    assert_eq!(answer["queuedPromptId"], json!(chat.waiting()[0].id));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_message_a_restart_cut_off_goes_out_first_and_once() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    cut_off(&chat, "Refactor the parser", "Now commit it");
    chat.answers();
    restarted(&chat);
    let _queue = chat.runs_queue();
    all_taken(&host, &["Refactor the parser", "Now commit it"]).await;
    assert!(chat.waiting().is_empty());
}

/// GitHub #1535: a message that reached an agent waiting for an approval refused its tool call.
#[tokio::test(flavor = "multi_thread")]
async fn no_message_reaches_an_agent_that_waits_for_an_approval() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    let card = json!({ "kind": "approval", "tool": "Bash", "summary": "rm -rf build" });
    *host.asks.lock().unwrap() = card.clone();
    // Opening the chat already made its status idle; the card is what still waits.
    chat.set(
        "agentActivity",
        json!({ "activity": "idle", "sessionChatPrompt": card.to_string() }),
    );
    row(&chat, 0, "queued before", "queued");
    let answer = chat.write("sent now").await;
    assert_eq!(answer["queuedReason"], "waitingForAnswer", "{answer}");
    nothing_taken(&host).await;
    assert_eq!(chat.waiting().len(), 2);
    // The user answered it.
    *host.asks.lock().unwrap() = Value::Null;
    chat.set("agentActivity", json!({ "activity": "idle" }));
    all_taken(&host, &["queued before", "sent now"]).await;
}

/// GitHub #1596: one refused model change held every later message for good.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_model_change_holds_no_message() {
    let chat = Chat::new("claude", json!({}));
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_model_selections (projectId, sessionId, selectionId, model, effort, state, errorMessage, retryAt) VALUES (?1, ?2, 'pick', 'claude-opus-5-6', '', 'failed', 'The agent refused it.', 0)",
            rusqlite::params![chat.project, chat.session],
        )
        .unwrap();
    let host = Host::open(&chat, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = chat.write("sent now").await;
    assert!(answer["queuedReason"].is_null(), "{answer}");
    row(&chat, 0, "queued", "queued");
    let _queue = chat.runs_queue();
    all_taken(&host, &["sent now", "queued"]).await;
}

/// A stand-in Native host that also handles `"model"` commands so tests can return exact agent
/// error replies without launching any real CLI or spending credits.
struct ModelHost {
    taken: Arc<Mutex<Vec<String>>>,
    model_attempts: Arc<Mutex<usize>>,
    task: tokio::task::JoinHandle<()>,
}

impl ModelHost {
    fn open(chat: &Chat, model_error: &'static str) -> Self {
        let taken = Arc::new(Mutex::new(Vec::new()));
        let model_attempts = Arc::new(Mutex::new(0usize));
        let (state, log, attempts, agent) = (
            chat.state.clone(),
            taken.clone(),
            model_attempts.clone(),
            chat.agent,
        );
        let reference = json!(format!(
            "{}:{}:{}",
            state.metadata.server_id, chat.project, chat.session
        ));
        let task = tokio::spawn(async move {
            loop {
                let poll = json!({
                    "action": "poll", "sessionRef": reference, "agent": format!("acp:{agent}"),
                    "pid": 1, "instance": "i1", "version": 1,
                    "capabilities": ["state", "send", "model"], "holdMs": 500,
                });
                let answer = crate::pi_chat_channel::dispatch(&state, poll.as_object().unwrap())
                    .await
                    .unwrap();
                for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                    let kind = command["kind"].as_str().unwrap_or_default();
                    let ack = if kind == "model" {
                        *attempts.lock().unwrap() += 1;
                        json!({
                            "action": "ack", "sessionRef": reference,
                            "id": command["id"], "ok": false, "error": model_error,
                        })
                    } else if kind == "state" {
                        json!({
                            "action": "ack", "sessionRef": reference,
                            "id": command["id"], "ok": true,
                            "result": {
                                "family": agent, "working": false, "childExited": false,
                                "nativeSessionId": "x", "pendingPermission": Value::Null,
                            },
                        })
                    } else {
                        if kind == "send" {
                            let text = command["params"]["text"].as_str().unwrap_or_default();
                            log.lock().unwrap().push(text.to_string());
                        }
                        json!({
                            "action": "ack", "sessionRef": reference,
                            "id": command["id"], "ok": true, "result": { "accepted": true },
                        })
                    };
                    let _ =
                        crate::pi_chat_channel::dispatch(&state, ack.as_object().unwrap()).await;
                }
            }
        });
        Self {
            taken,
            model_attempts,
            task,
        }
    }

    fn taken(&self) -> Vec<String> {
        self.taken
            .lock()
            .unwrap()
            .iter()
            .map(|text| ghostex_gx_chat_core::session::appended_notes::without_added_notes(text))
            .collect()
    }

    fn attempts(&self) -> usize {
        *self.model_attempts.lock().unwrap()
    }

    async fn wait_for_messages(&self, expected: &[&str]) {
        for _ in 0..600 {
            if self.taken().len() >= expected.len() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(self.taken(), expected);
    }
}

impl Drop for ModelHost {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn wait_for_model_channel(chat: &Chat) {
    for _ in 0..100 {
        if crate::acp::channel::live(&chat.project, &chat.session, "model").is_some() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("model channel never came up");
}

fn enqueue_model_pick(chat: &Chat, model: &str, effort: &str) {
    let params = json!({
        "projectId": chat.project,
        "sessionId": chat.session,
        "model": model,
        "effort": effort,
        "scope": "default",
    });
    crate::session_chat_model_selection::enqueue(&chat.state, params.as_object().unwrap()).unwrap();
}

/// GitHub #2774: a permanent 429 ("Usage credits are required for this model") must fail at once,
/// raise the red dot and "Model change failed" state, and send waiting messages in FIFO order.
#[tokio::test(flavor = "multi_thread")]
async fn permanent_model_change_failure_unblocks_waiting_first_message_at_once() {
    let chat = Chat::new("claude", json!({}));
    let host = ModelHost::open(
        &chat,
        "API error: 429 Usage credits are required for this model · model not changed",
    );
    wait_for_model_channel(&chat).await;
    enqueue_model_pick(&chat, "claude-fable-5-2", "high");
    let first = chat.write("first waiting message").await;
    assert_eq!(first["queued"], true, "{first}");
    let second = chat.write("second waiting message").await;
    assert_eq!(second["queued"], true, "{second}");

    let _queue = chat.runs_queue();
    host.wait_for_messages(&["first waiting message", "second waiting message"])
        .await;

    let pending = crate::session_chat_model_selection::read_pending_for_state(
        &chat.state,
        &chat.project,
        &chat.session,
    )
    .expect("failed selection stays for Model change failed row");
    assert_eq!(pending.state, "failed");
    assert_eq!(
        pending.error_message.as_deref(),
        Some("Usage credits are required for this model.")
    );
    assert_eq!(host.attempts(), 1, "permanent failure must not retry");
    let dot_reason = chat.runtime("/sessionChatModelSelectionFailure");
    assert!(
        dot_reason
            .as_str()
            .is_some_and(|s| s.contains("Usage credits are required for this model.")),
        "expected red-dot failure reason, got {dot_reason}"
    );
    assert!(chat.waiting().is_empty());
}

/// GitHub #2774: a passing 429 ("Too Many Requests") retries within 30 seconds, persists its
/// failure clock across a server restart, fails at 30 seconds, and sends messages queued while
/// the change was already failing in order.
#[tokio::test(flavor = "multi_thread")]
async fn transient_model_change_failure_ends_at_thirty_seconds_after_restart() {
    let chat = Chat::new("claude", json!({}));
    let host = ModelHost::open(&chat, "API error: 429 Too Many Requests");
    wait_for_model_channel(&chat).await;
    enqueue_model_pick(&chat, "claude-fable-5-2", "high");

    let stop = chat.runs_queue();
    chat.until("first transient failure persisted", |c| {
        crate::session_chat_model_selection::read_pending_for_state(
            &c.state, &c.project, &c.session,
        )
        .is_some_and(|p| p.state == "queued" && p.failing_since > 0)
    })
    .await;
    assert_eq!(
        chat.runtime("/sessionChatModelSelectionFailure"),
        Value::Null,
        "red dot must not appear on the first passing 429"
    );

    // Send messages while the change is already failing.
    let first = chat.write("sent while failing 1").await;
    assert_eq!(first["queued"], true, "{first}");
    let second = chat.write("sent while failing 2").await;
    assert_eq!(second["queued"], true, "{second}");
    assert_eq!(chat.waiting().len(), 2);
    assert!(host.taken().is_empty());

    // Simulate a gxserver restart right before the 30-second deadline expires: backdate
    // failingSince to 29.5s ago so the post-restart retry crosses 30s without a 30s test wait.
    let _ = stop.send(());
    tokio::time::sleep(Duration::from_millis(150)).await;
    let now_ms = chrono::Utc::now().timestamp_millis();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "UPDATE session_chat_model_selections SET failingSince = ?3, retryAt = ?4 WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![chat.project, chat.session, now_ms - 29_500, now_ms + 500],
        )
        .unwrap();
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();

    // Still queued right after restart (29.5s < 30s), with failingSince preserved.
    let after_restart = crate::session_chat_model_selection::read_pending_for_state(
        &chat.state,
        &chat.project,
        &chat.session,
    )
    .unwrap();
    assert_eq!(after_restart.state, "queued");
    assert_eq!(after_restart.failing_since, now_ms - 29_500);

    let _queue2 = chat.runs_queue();
    host.wait_for_messages(&["sent while failing 1", "sent while failing 2"])
        .await;

    let failed = crate::session_chat_model_selection::read_pending_for_state(
        &chat.state,
        &chat.project,
        &chat.session,
    )
    .unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.error_message.as_deref(), Some("Too Many Requests."));
    assert!(
        host.attempts() >= 2,
        "expected a retry after restart before failing at 30s, got {}",
        host.attempts()
    );
    let dot_reason = chat.runtime("/sessionChatModelSelectionFailure");
    assert!(
        dot_reason
            .as_str()
            .is_some_and(|s| s.contains("Too Many Requests.")),
        "expected red-dot reason after 30s timeout, got {dot_reason}"
    );
    assert!(chat.waiting().is_empty());
}

/// GitHub #2774: a chat already stuck in `queued` with a recorded permanent error before updating
/// gets freed immediately on startup recovery and sends its waiting first message.
#[tokio::test(flavor = "multi_thread")]
async fn stuck_model_change_from_older_release_frees_on_update() {
    let chat = Chat::new(
        "claude",
        json!({
            "sessionChatModelSelectionFailure": "The change to claude-fable-5-2 high failed: Native model change failed: API error: 429 Usage credits are required for this model · model not changed",
        }),
    );
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_model_selections (projectId, sessionId, selectionId, model, effort, state, errorMessage, retryAt, failingSince) VALUES (?1, ?2, 'old-pick', 'claude-fable-5-2', 'high', 'queued', 'Native model change failed: API error: 429 Usage credits are required for this model · model not changed', 0, 0)",
            rusqlite::params![chat.project, chat.session],
        )
        .unwrap();
    row(&chat, 0, "stuck first message", "queued");

    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    let recovered = crate::session_chat_model_selection::read_pending_for_state(
        &chat.state,
        &chat.project,
        &chat.session,
    )
    .unwrap();
    assert_eq!(recovered.state, "failed");
    assert_eq!(
        recovered.error_message.as_deref(),
        Some("Usage credits are required for this model.")
    );

    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    all_taken(&host, &["stuck first message"]).await;
    assert!(chat.waiting().is_empty());
}

/// W1596: when a session recovers after a wake failure and accepts a new message, a recent
/// wake-failed thread report is auto-requeued and delivered instead of staying pinned at the
/// bottom of the chat.
#[tokio::test(flavor = "multi_thread")]
async fn recent_wake_failed_thread_report_delivers_when_session_accepts_new_message() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let recent = (chrono::Utc::now() - chrono::Duration::minutes(25)).to_rfc3339();
    let report = "Ghostex thread report: finished its turn. Its final message:\n\nBuild green.";
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, errorMessage, createdAt, updatedAt, startupSend, version, paused) VALUES ('Qwake_recent', ?1, ?2, 0, ?3, 'failed', 'The session could not be started after 5 tries: account ST unavailable', ?4, ?4, 1, 1, 0)",
            rusqlite::params![chat.project, chat.session, report, recent],
        )
        .unwrap();

    let _queue = chat.runs_queue();
    let answer = chat.write("check status").await;
    assert_eq!(answer["queued"], true, "{answer}");

    all_taken(&host, &["check status", report]).await;
    assert!(chat.waiting().is_empty());
}

/// W1596: a stale (>24h) wake-failed automatic thread report is dropped cleanly once the session
/// is healthy and accepts a new turn, whereas a stale (>24h) real user message is never dropped
/// and can still be manually retried with a refreshed wake window.
#[tokio::test(flavor = "multi_thread")]
async fn stale_wake_failed_report_drops_while_old_user_message_stays_retryable() {
    let chat = Chat::new("claude", json!({}));
    let host = Host::open(&chat, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let old = (chrono::Utc::now() - chrono::Duration::hours(26)).to_rfc3339();
    let stale_report = "Ghostex thread report: finished its turn. Its final message:\n\nAPI Error.";
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, errorMessage, createdAt, updatedAt, startupSend, version, paused) VALUES ('Qwake_stale_rep', ?1, ?2, 0, ?3, 'failed', 'The session could not be started after 5 tries: account ST unavailable', ?4, ?4, 1, 1, 0)",
            rusqlite::params![chat.project, chat.session, stale_report, old],
        )
        .unwrap();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, errorMessage, createdAt, updatedAt, startupSend, version, paused) VALUES ('Qwake_old_user', ?1, ?2, 1, 'old user ask', 'failed', 'The session could not be started after 5 tries: account ST unavailable', ?3, ?3, 1, 1, 0)",
            rusqlite::params![chat.project, chat.session, old],
        )
        .unwrap();

    let _queue = chat.runs_queue();
    let answer = chat.write("fresh turn").await;
    assert_eq!(answer["queued"], true, "{answer}");
    all_taken(&host, &["fresh turn"]).await;

    // Stale automatic report is gone; old real user message is preserved as failed.
    let waiting = chat.waiting();
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].id, "Qwake_old_user");
    assert_eq!(waiting[0].state, "failed");

    // Manual Retry on the >24h user message refreshes its wake window and delivers it.
    let retry_body = json!({
        "params": {
            "projectId": chat.project,
            "sessionId": chat.session,
            "promptId": "Qwake_old_user",
            "retry": true,
        }
    });
    let resp = crate::session_chat_queue_runtime::handle_session_chat_queue_http(
        &chat.state,
        "/api/updateSessionChatQueuedPrompt".to_string(),
        "req-retry-old".to_string(),
        &retry_body,
    )
    .await;
    assert!(resp.response.status().is_success());

    all_taken(&host, &["fresh turn", "old user ask"]).await;
    assert!(chat.waiting().is_empty());
}
