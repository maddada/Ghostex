//! Regression tests proving paused queued prompts never send automatically — whether paused by a
//! user clicking Pause or by a late rewind failure — and that a message already being handed over
//! is never shown as paused while still going out.
use super::*;
use crate::session_chat_queue::{
    current_delivery_still_wanted, deliver_session_chat_queued_prompt, enqueue_session_chat_prompt,
    handle_session_chat_queue_endpoint, pause_queued_prompts_for_session,
    read_session_chat_queue_snapshot_with, SessionChatQueueDeliveryOptions, SessionChatQueueSender,
    SESSION_CHAT_QUEUE_STATE_QUEUED, SESSION_CHAT_QUEUE_STATE_SENDING,
};
use crate::session_chat_rewind::native::{
    clear_late_failure, late_failure_generation, test_response_wait, test_wake,
};
use crate::session_chat_send_wake::WakeOutcome;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

struct QueuePauseFixture {
    state: Arc<AppState>,
    project: String,
    session: String,
    _temp: tempfile::TempDir,
}

impl QueuePauseFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
        let db = open_gxserver_database(&state.paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repo
            .create_project(
                json!({ "name": "PauseRace", "path": temp.path() })
                    .as_object()
                    .unwrap(),
            )
            .unwrap()["projectId"]
            .as_str()
            .unwrap()
            .to_string();
        let conversation = uuid::Uuid::new_v4().to_string();
        let transcript = temp.path().join(format!("{conversation}.jsonl"));
        let rows = [
            json!({
                "type": "user",
                "uuid": "u1",
                "parentUuid": Value::Null,
                "message": { "role": "user", "content": "first prompt" },
            }),
            json!({
                "type": "assistant",
                "uuid": "a1",
                "parentUuid": "u1",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "first reply" }] },
            }),
            json!({
                "type": "user",
                "uuid": "u2",
                "parentUuid": "a1",
                "message": { "role": "user", "content": "second prompt" },
            }),
            json!({
                "type": "assistant",
                "uuid": "a2",
                "parentUuid": "u2",
                "message": { "role": "assistant", "content": [{ "type": "text", "text": "second reply" }] },
            }),
        ];
        let mut content = String::new();
        for row in rows {
            content.push_str(&row.to_string());
            content.push('\n');
        }
        std::fs::write(&transcript, content).unwrap();
        let session = repo
            .create_session(
                json!({
                    "projectId": project,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Queue Pause Test",
                    "lifecycleState": "running",
                    "runtimeSettings": {
                        "agentName": "claude",
                        "agentActivity": { "activity": "idle" },
                        "nonCliMode": true,
                        "acpMode": true,
                        "acpFamily": "claude",
                        "agentSessionId": conversation,
                        "agentSessionPath": transcript,
                        "firstPrompt": "first",
                        "hasConversation": true,
                        "firstUserMessage": "first",
                    },
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        Self {
            state,
            project,
            session,
            _temp: temp,
        }
    }

    fn pause_click(&self, prompt_id: &str) -> Result<(), crate::domain::DomainStateError> {
        let params = json!({
            "projectId": self.project,
            "sessionId": self.session,
            "promptId": prompt_id,
            "paused": true,
        });
        handle_session_chat_queue_endpoint(
            &self.state.paths,
            self.state.metadata.server_id.as_str(),
            "/api/updateSessionChatQueuedPrompt",
            params.as_object().unwrap(),
        )
        .map(|_| ())
    }

    fn snapshot(&self) -> crate::session_chat_queue::SessionChatQueueSnapshot {
        let db = open_gxserver_database(&self.state.paths).unwrap();
        read_session_chat_queue_snapshot_with(&db, &self.project, &self.session)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_delivery_refuses_row_paused_by_user_click() {
    let fixture = QueuePauseFixture::new();
    let prompt = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        enqueue_session_chat_prompt(&db, &fixture.project, &fixture.session, "hold me", false)
            .unwrap()
    };

    // User clicks Pause right after the scheduler picked this row and before claim_prompt runs.
    fixture.pause_click(&prompt.id).unwrap();

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_sender = calls.clone();
    let sender: SessionChatQueueSender = Arc::new(move |_text, _images| {
        calls_sender.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    });

    let delivery = deliver_session_chat_queued_prompt(
        &fixture.state.paths,
        fixture.state.metadata.server_id.as_str(),
        &fixture.project,
        &fixture.session,
        &prompt.id,
        &sender,
        SessionChatQueueDeliveryOptions {
            hold_when_composer_missing: false,
            allow_paused: false,
        },
    )
    .await
    .unwrap();

    assert!(!delivery.sent, "paused row must never be delivered");
    assert!(delivery.held && delivery.held_for_busy);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "sender must not be called");
    let snap = fixture.snapshot();
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].state, SESSION_CHAT_QUEUE_STATE_QUEUED);
    assert!(snap.queue[0].paused);
    assert_eq!(snap.queue[0].wait_label.as_deref(), Some("Paused"));
}

#[tokio::test(flavor = "multi_thread")]
async fn automatic_delivery_refuses_row_paused_by_late_rewind_failure() {
    let fixture = QueuePauseFixture::new();
    let prompt = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "edited prompt after late rewind",
            true,
        )
        .unwrap()
    };

    // Late rewind failure pauses the queued row before an already-spawned scheduler task reaches
    // claim_prompt (the exact Check 8 race).
    let paused = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        pause_queued_prompts_for_session(&db, &fixture.project, &fixture.session).unwrap()
    };
    assert_eq!(paused, 1);

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_sender = calls.clone();
    let sender: SessionChatQueueSender = Arc::new(move |_text, _images| {
        calls_sender.fetch_add(1, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    });

    let delivery = deliver_session_chat_queued_prompt(
        &fixture.state.paths,
        fixture.state.metadata.server_id.as_str(),
        &fixture.project,
        &fixture.session,
        &prompt.id,
        &sender,
        SessionChatQueueDeliveryOptions {
            hold_when_composer_missing: false,
            allow_paused: false,
        },
    )
    .await
    .unwrap();

    assert!(!delivery.sent);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let snap = fixture.snapshot();
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].state, SESSION_CHAT_QUEUE_STATE_QUEUED);
    assert!(snap.queue[0].paused);
    assert!(
        !snap.queue[0].startup_send,
        "paused-later row must clear startupSend so the user gets Resume and Send now"
    );
    assert_eq!(snap.queue[0].wait_label.as_deref(), Some("Paused"));
    assert!(snap.queue[0].send_now);
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_click_while_sending_is_refused_and_never_shown_paused() {
    let fixture = QueuePauseFixture::new();
    let prompt = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "already going out",
            false,
        )
        .unwrap()
    };

    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered_sender = entered.clone();
    let release_sender = release.clone();
    let delivered_texts = Arc::new(Mutex::new(Vec::<String>::new()));
    let delivered_clone = delivered_texts.clone();
    let sender: SessionChatQueueSender = Arc::new(move |text, _images| {
        let entered = entered_sender.clone();
        let release = release_sender.clone();
        let delivered = delivered_clone.clone();
        Box::pin(async move {
            entered.notify_one();
            release.notified().await;
            delivered.lock().unwrap().push(text);
            Ok(())
        })
    });

    let paths = fixture.state.paths.clone();
    let server_id = fixture.state.metadata.server_id.clone();
    let project = fixture.project.clone();
    let session = fixture.session.clone();
    let prompt_id = prompt.id.clone();
    let deliver_task = tokio::spawn(async move {
        deliver_session_chat_queued_prompt(
            &paths,
            &server_id,
            &project,
            &session,
            &prompt_id,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("delivery must enter sending");

    // Clicking Pause while the message is already being handed over must be refused.
    let err = fixture
        .pause_click(&prompt.id)
        .expect_err("Pause on a sending row must fail");
    assert_eq!(err.code, "badRequest");

    let snap = fixture.snapshot();
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].state, SESSION_CHAT_QUEUE_STATE_SENDING);
    assert!(
        !snap.queue[0].paused,
        "a sending row must never be shown as paused"
    );
    assert_ne!(snap.queue[0].wait_label.as_deref(), Some("Paused"));

    release.notify_one();
    let delivery = deliver_task.await.unwrap().unwrap();
    assert!(delivery.sent);
    assert_eq!(
        *delivered_texts.lock().unwrap(),
        vec!["already going out".to_string()]
    );
    assert!(fixture.snapshot().queue.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn late_rewind_failure_does_not_show_handed_over_sending_row_as_paused() {
    let fixture = QueuePauseFixture::new();
    let (sending_prompt, waiting_prompt) = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        let first = enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "already handed over",
            false,
        )
        .unwrap();
        let second = enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "still waiting in queue",
            false,
        )
        .unwrap();
        (first, second)
    };

    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered_sender = entered.clone();
    let release_sender = release.clone();
    let delivered_texts = Arc::new(Mutex::new(Vec::<String>::new()));
    let delivered_clone = delivered_texts.clone();
    let sender: SessionChatQueueSender = Arc::new(move |text, _images| {
        let entered = entered_sender.clone();
        let release = release_sender.clone();
        let delivered = delivered_clone.clone();
        Box::pin(async move {
            entered.notify_one();
            release.notified().await;
            delivered.lock().unwrap().push(text);
            Ok(())
        })
    });

    let paths = fixture.state.paths.clone();
    let server_id = fixture.state.metadata.server_id.clone();
    let project = fixture.project.clone();
    let session = fixture.session.clone();
    let sending_id = sending_prompt.id.clone();
    let deliver_task = tokio::spawn(async move {
        deliver_session_chat_queued_prompt(
            &paths,
            &server_id,
            &project,
            &session,
            &sending_id,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("delivery must enter sending");

    // Late rewind failure pauses ONLY queued rows, never a row already being handed over.
    let paused = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        pause_queued_prompts_for_session(&db, &fixture.project, &fixture.session).unwrap()
    };
    assert_eq!(paused, 1, "only the queued row must be paused");

    let snap = fixture.snapshot();
    let sending_row = snap
        .queue
        .iter()
        .find(|row| row.id == sending_prompt.id)
        .expect("sending row present");
    assert_eq!(sending_row.state, SESSION_CHAT_QUEUE_STATE_SENDING);
    assert!(
        !sending_row.paused,
        "a message already being handed over must never be shown as paused"
    );
    assert_ne!(sending_row.wait_label.as_deref(), Some("Paused"));

    let waiting_row = snap
        .queue
        .iter()
        .find(|row| row.id == waiting_prompt.id)
        .expect("waiting row present");
    assert_eq!(waiting_row.state, SESSION_CHAT_QUEUE_STATE_QUEUED);
    assert!(waiting_row.paused);
    assert_eq!(waiting_row.wait_label.as_deref(), Some("Paused"));

    release.notify_one();
    let delivery = deliver_task.await.unwrap().unwrap();
    assert!(delivery.sent);
    assert_eq!(
        *delivered_texts.lock().unwrap(),
        vec!["already handed over".to_string()]
    );
    let after = fixture.snapshot();
    assert_eq!(after.queue.len(), 1);
    assert_eq!(after.queue[0].id, waiting_prompt.id);
    assert!(after.queue[0].paused);
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_send_now_on_paused_row_sends_and_never_shows_paused_while_sending() {
    let fixture = QueuePauseFixture::new();
    let prompt = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "send me manually",
            false,
        )
        .unwrap()
    };
    fixture.pause_click(&prompt.id).unwrap();
    assert!(fixture.snapshot().queue[0].paused);

    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered_sender = entered.clone();
    let release_sender = release.clone();
    let delivered_texts = Arc::new(Mutex::new(Vec::<String>::new()));
    let delivered_clone = delivered_texts.clone();
    let sender: SessionChatQueueSender = Arc::new(move |text, _images| {
        let entered = entered_sender.clone();
        let release = release_sender.clone();
        let delivered = delivered_clone.clone();
        Box::pin(async move {
            entered.notify_one();
            release.notified().await;
            delivered.lock().unwrap().push(text);
            Ok(())
        })
    });

    let paths = fixture.state.paths.clone();
    let server_id = fixture.state.metadata.server_id.clone();
    let project = fixture.project.clone();
    let session = fixture.session.clone();
    let prompt_id = prompt.id.clone();
    let deliver_task = tokio::spawn(async move {
        deliver_session_chat_queued_prompt(
            &paths,
            &server_id,
            &project,
            &session,
            &prompt_id,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: true,
            },
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("manual Send now must claim the paused row");

    let snap = fixture.snapshot();
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].state, SESSION_CHAT_QUEUE_STATE_SENDING);
    assert!(
        !snap.queue[0].paused,
        "manual Send now must not show the sending row as paused"
    );
    assert_ne!(snap.queue[0].wait_label.as_deref(), Some("Paused"));

    release.notify_one();
    let delivery = deliver_task.await.unwrap().unwrap();
    assert!(delivery.sent);
    assert_eq!(
        *delivered_texts.lock().unwrap(),
        vec!["send me manually".to_string()]
    );
    assert!(fixture.snapshot().queue.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn unhanded_sending_row_aborts_at_handover_on_late_rewind_failure_and_pauses() {
    let fixture = QueuePauseFixture::new();
    // Put session to sleep so rewind uses `test_wake` + fake host.
    {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
        repo.update_session(
            json!({
                "projectId": fixture.project,
                "sessionId": fixture.session,
                "lifecycleState": "sleeping",
            })
            .as_object()
            .unwrap(),
        )
        .unwrap();
    }
    let prompt = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "claimed before late rewind failed",
            true,
        )
        .unwrap()
    };

    // Start an automatic delivery BEFORE the rewind starts, paused right before hand-over.
    let entered = Arc::new(tokio::sync::Notify::new());
    let proceed_handover = Arc::new(tokio::sync::Notify::new());
    let entered_sender = entered.clone();
    let proceed_sender = proceed_handover.clone();
    let paths_sender = fixture.state.paths.clone();
    let reached_agent = Arc::new(AtomicUsize::new(0));
    let reached_clone = reached_agent.clone();
    let sender: SessionChatQueueSender = Arc::new(move |_text, _images| {
        let entered = entered_sender.clone();
        let proceed = proceed_sender.clone();
        let paths = paths_sender.clone();
        let reached = reached_clone.clone();
        Box::pin(async move {
            entered.notify_one();
            proceed.notified().await;
            // Exact hand-over check performed by `send.rs` right before sending to the agent.
            if !current_delivery_still_wanted(&paths) {
                return Err(crate::accounts::continuation::not_ready_error());
            }
            reached.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    });

    let d_paths = fixture.state.paths.clone();
    let d_server = fixture.state.metadata.server_id.clone();
    let d_project = fixture.project.clone();
    let d_session = fixture.session.clone();
    let d_prompt = prompt.id.clone();
    let deliver_task = tokio::spawn(async move {
        deliver_session_chat_queued_prompt(
            &d_paths,
            &d_server,
            &d_project,
            &d_session,
            &d_prompt,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("delivery must be claimed in sending state");

    // Now run a detached rewind that returns in-progress and then fails late.
    test_response_wait::set(
        &fixture.project,
        &fixture.session,
        Duration::from_millis(100),
    );
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_hook = wakes.clone();
    test_wake::set(&fixture.project, &fixture.session, move || {
        wakes_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });
    let rewind_seen = Arc::new(tokio::sync::Notify::new());
    let rewind_seen_host = rewind_seen.clone();
    let allow_fail = Arc::new(tokio::sync::Notify::new());
    let allow_fail_host = allow_fail.clone();
    let host_state = fixture.state.clone();
    let host_project = fixture.project.clone();
    let host_session = fixture.session.clone();
    let host_wakes = wakes.clone();
    let host = tokio::spawn(async move {
        while host_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        {
            let db = open_gxserver_database(&host_state.paths).unwrap();
            let repo = DomainRepository::new(&db, host_state.metadata.server_id.as_str());
            repo.update_session(
                json!({
                    "projectId": host_project,
                    "sessionId": host_session,
                    "lifecycleState": "running",
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        }
        let reference = json!(format!(
            "{}:{}:{}",
            host_state.metadata.server_id, host_project, host_session
        ));
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": reference,
                "agent": "acp:claude",
                "pid": 9,
                "instance": "i-unhanded-sending",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&host_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                if command["kind"] == "rewind" {
                    rewind_seen_host.notify_one();
                    allow_fail_host.notified().await;
                    let ack = json!({
                        "action": "ack",
                        "sessionRef": reference,
                        "id": command["id"],
                        "ok": false,
                        "error": "host refused rewind",
                    });
                    let _ = crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap())
                        .await;
                }
            }
        }
    });

    let gen_before = late_failure_generation(&fixture.project, &fixture.session);
    let body = json!({
        "params": {
            "projectId": fixture.project,
            "sessionId": fixture.session,
            "messageId": "u2",
        }
    });
    let routed = crate::session_chat_rewind::handle_rewind_session_chat_http(
        &fixture.state,
        "/api/rewindSessionChat".to_string(),
        "r-unhanded".to_string(),
        &body,
    )
    .await;
    test_response_wait::clear(&fixture.project, &fixture.session);
    assert!(routed.response.status().is_success());

    tokio::time::timeout(Duration::from_secs(5), rewind_seen.notified())
        .await
        .expect("host must receive rewind command");
    allow_fail.notify_one();

    for _ in 0..100 {
        if late_failure_generation(&fixture.project, &fixture.session) != gen_before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_ne!(
        late_failure_generation(&fixture.project, &fixture.session),
        gen_before
    );
    // While still `sending`, the row must NEVER be shown as paused.
    let mid_snap = fixture.snapshot();
    assert_eq!(mid_snap.queue.len(), 1);
    assert_eq!(mid_snap.queue[0].state, SESSION_CHAT_QUEUE_STATE_SENDING);
    assert!(!mid_snap.queue[0].paused);
    assert_ne!(mid_snap.queue[0].wait_label.as_deref(), Some("Paused"));

    // Release the delivery right at hand-over: it must abort and flip atomically to queued+paused.
    proceed_handover.notify_one();
    let delivery = deliver_task.await.unwrap().unwrap();
    assert!(!delivery.sent);
    assert!(delivery.held && delivery.held_for_busy);
    assert_eq!(reached_agent.load(Ordering::SeqCst), 0);

    for _ in 0..80 {
        if !crate::session_chat_rewind::rewind_in_flight(&fixture.project, &fixture.session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    host.abort();
    test_wake::clear(&fixture.project, &fixture.session);
    crate::pi_chat_channel::close_for_session(&fixture.project, &fixture.session);

    let after = fixture.snapshot();
    assert_eq!(after.queue.len(), 1);
    assert_eq!(after.queue[0].state, SESSION_CHAT_QUEUE_STATE_QUEUED);
    assert!(after.queue[0].paused);
    assert!(
        !after.queue[0].startup_send,
        "refused sending row paused for late rewind must clear startupSend"
    );
    assert_eq!(after.queue[0].wait_label.as_deref(), Some("Paused"));
    assert!(after.queue[0].send_now);
    let notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
        &fixture.project,
        &fixture.session,
        None,
    )
    .expect("late rewind failure notice must exist");
    assert!(
        notice
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("Queued messages were paused"),
        "{notice:?}"
    );
    clear_late_failure(&fixture.project, &fixture.session);
}

#[tokio::test(flavor = "multi_thread")]
async fn composer_send_queued_after_late_rewind_failure_is_born_paused() {
    let fixture = QueuePauseFixture::new();
    {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
        repo.update_session(
            json!({
                "projectId": fixture.project,
                "sessionId": fixture.session,
                "lifecycleState": "sleeping",
            })
            .as_object()
            .unwrap(),
        )
        .unwrap();
    }

    test_response_wait::set(
        &fixture.project,
        &fixture.session,
        Duration::from_millis(100),
    );
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_hook = wakes.clone();
    test_wake::set(&fixture.project, &fixture.session, move || {
        wakes_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });
    let rewind_seen = Arc::new(tokio::sync::Notify::new());
    let rewind_seen_host = rewind_seen.clone();
    let allow_fail = Arc::new(tokio::sync::Notify::new());
    let allow_fail_host = allow_fail.clone();
    let host_state = fixture.state.clone();
    let host_project = fixture.project.clone();
    let host_session = fixture.session.clone();
    let host_wakes = wakes.clone();
    let host = tokio::spawn(async move {
        while host_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        {
            let db = open_gxserver_database(&host_state.paths).unwrap();
            let repo = DomainRepository::new(&db, host_state.metadata.server_id.as_str());
            repo.update_session(
                json!({
                    "projectId": host_project,
                    "sessionId": host_session,
                    "lifecycleState": "running",
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        }
        let reference = json!(format!(
            "{}:{}:{}",
            host_state.metadata.server_id, host_project, host_session
        ));
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": reference,
                "agent": "acp:claude",
                "pid": 10,
                "instance": "i-composer-dekker",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&host_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                if command["kind"] == "rewind" {
                    rewind_seen_host.notify_one();
                    allow_fail_host.notified().await;
                    let ack = json!({
                        "action": "ack",
                        "sessionRef": reference,
                        "id": command["id"],
                        "ok": false,
                        "error": "host refused rewind",
                    });
                    let _ = crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap())
                        .await;
                }
            }
        }
    });

    let gen_before = late_failure_generation(&fixture.project, &fixture.session);
    let body = json!({
        "params": {
            "projectId": fixture.project,
            "sessionId": fixture.session,
            "messageId": "u2",
        }
    });
    let routed = crate::session_chat_rewind::handle_rewind_session_chat_http(
        &fixture.state,
        "/api/rewindSessionChat".to_string(),
        "r-dekker".to_string(),
        &body,
    )
    .await;
    test_response_wait::clear(&fixture.project, &fixture.session);
    assert!(routed.response.status().is_success());

    tokio::time::timeout(Duration::from_secs(5), rewind_seen.notified())
        .await
        .expect("host must receive rewind command");
    allow_fail.notify_one();

    // Wait for the late rewind failure to complete AND drop `RewindInFlightGuard`.
    for _ in 0..100 {
        if !crate::session_chat_rewind::rewind_in_flight(&fixture.project, &fixture.session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    host.abort();
    test_wake::clear(&fixture.project, &fixture.session);
    crate::pi_chat_channel::close_for_session(&fixture.project, &fixture.session);
    assert_ne!(
        late_failure_generation(&fixture.project, &fixture.session),
        gen_before
    );

    // Simulate a composer send that saw `rewind_in_flight == true` before the failure and only
    // reaches `queue_startup_send_for_rewind` after `RewindInFlightGuard` already dropped.
    let params = json!({
        "projectId": fixture.project,
        "sessionId": fixture.session,
        "text": "typed during rewind",
    });
    let target = crate::session_chat_send::resolve_session_chat_send_target(
        &fixture.state,
        params.as_object().unwrap(),
        "sendSessionChatMessage",
    )
    .unwrap();
    let queued = crate::session_chat_send_wake::queue_startup_send_for_rewind(
        &fixture.state,
        "/api/sendSessionChatMessage".to_string(),
        "r-composer".to_string(),
        params.as_object().unwrap(),
        &target,
        "typed during rewind",
        gen_before,
    );
    assert!(queued.response.status().is_success());

    let snap = fixture.snapshot();
    assert_eq!(snap.queue.len(), 1);
    assert_eq!(snap.queue[0].state, SESSION_CHAT_QUEUE_STATE_QUEUED);
    assert!(
        snap.queue[0].paused,
        "composer send racing a late rewind failure must be born paused: {:?}",
        snap.queue[0]
    );
    assert!(
        !snap.queue[0].startup_send,
        "born-paused row must clear startupSend so it is not stuck behind a local spinner"
    );
    assert_eq!(snap.queue[0].wait_label.as_deref(), Some("Paused"));
    assert!(snap.queue[0].send_now);
    let notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
        &fixture.project,
        &fixture.session,
        None,
    )
    .expect("notice must stay present");
    assert!(
        notice
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("Queued messages were paused"),
        "{notice:?}"
    );
    clear_late_failure(&fixture.project, &fixture.session);
}

#[tokio::test(flavor = "multi_thread")]
async fn pi_chat_channel_withdraw_unwanted_wakes_unpicked_and_keeps_picked() {
    let fixture = QueuePauseFixture::new();
    let reference = json!(format!(
        "{}:{}:{}",
        fixture.state.metadata.server_id, fixture.project, fixture.session
    ));
    let open_poll = json!({
        "action": "poll",
        "sessionRef": reference,
        "agent": "acp:claude",
        "pid": 11,
        "instance": "i-withdraw",
        "version": 1,
        "capabilities": ["state", "send", "rewind"],
        "holdMs": 1,
    });
    crate::pi_chat_channel::dispatch(&fixture.state, open_poll.as_object().unwrap())
        .await
        .unwrap();

    // 1) `StillWanted` returning false under the CHANNELS lock refuses before queueing.
    let (p1, s1) = (fixture.project.clone(), fixture.session.clone());
    let refused = tokio::task::spawn_blocking(move || {
        crate::pi_chat_channel::request_while(
            &p1,
            &s1,
            "send",
            json!({ "text": "refused at handover" }),
            Duration::from_secs(5),
            Some(Arc::new(|| false)),
        )
    })
    .await
    .unwrap();
    assert!(matches!(
        refused,
        Err(crate::pi_chat_channel::ChannelError::Unavailable(
            "no longer wanted"
        ))
    ));

    // 2) An unpicked withdrawable command is withdrawn immediately without waiting 3 s.
    let checked = Arc::new(AtomicBool::new(false));
    let checked_cb = checked.clone();
    let (p2, s2) = (fixture.project.clone(), fixture.session.clone());
    let started = Instant::now();
    let unpicked = tokio::task::spawn_blocking(move || {
        crate::pi_chat_channel::request_while(
            &p2,
            &s2,
            "send",
            json!({ "text": "withdrawn before poll" }),
            Duration::from_secs(5),
            Some(Arc::new(move || {
                checked_cb.store(true, Ordering::SeqCst);
                true
            })),
        )
    });
    for _ in 0..100 {
        if checked.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(checked.load(Ordering::SeqCst));
    tokio::time::sleep(Duration::from_millis(20)).await;
    crate::pi_chat_channel::withdraw_unwanted(&fixture.project, &fixture.session);
    let withdrawn = unpicked.await.unwrap();
    assert!(
        matches!(
            withdrawn,
            Err(crate::pi_chat_channel::ChannelError::Unavailable(
                "withdrawn"
            ))
        ),
        "{withdrawn:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "withdraw_unwanted must wake request_while immediately, took {:?}",
        started.elapsed()
    );
    let after_withdraw =
        crate::pi_chat_channel::dispatch(&fixture.state, open_poll.as_object().unwrap())
            .await
            .unwrap();
    assert!(
        after_withdraw["commands"].as_array().unwrap().is_empty(),
        "withdrawn command must never reach a later host poll"
    );

    // 3) A command already picked up by the host stays untouched by withdraw_unwanted.
    let (p3, s3) = (fixture.project.clone(), fixture.session.clone());
    let picked_req = tokio::task::spawn_blocking(move || {
        crate::pi_chat_channel::request_while(
            &p3,
            &s3,
            "send",
            json!({ "text": "already picked by host" }),
            Duration::from_secs(5),
            Some(Arc::new(|| true)),
        )
    });
    let mut picked_id = None;
    for _ in 0..40 {
        let poll = json!({
            "action": "poll",
            "sessionRef": reference,
            "agent": "acp:claude",
            "pid": 11,
            "instance": "i-withdraw",
            "version": 1,
            "capabilities": ["state", "send", "rewind"],
            "holdMs": 100,
        });
        let answer = crate::pi_chat_channel::dispatch(&fixture.state, poll.as_object().unwrap())
            .await
            .unwrap();
        if let Some(cmd) = answer["commands"].as_array().and_then(|c| c.first()) {
            picked_id = cmd["id"].as_str().map(str::to_string);
            break;
        }
    }
    let picked_id = picked_id.expect("host must pick up command");
    crate::pi_chat_channel::withdraw_unwanted(&fixture.project, &fixture.session);
    let ack = json!({
        "action": "ack",
        "sessionRef": reference,
        "id": picked_id,
        "ok": true,
        "result": { "accepted": true },
    });
    crate::pi_chat_channel::dispatch(&fixture.state, ack.as_object().unwrap())
        .await
        .unwrap();
    let ok = picked_req.await.unwrap();
    assert!(ok.is_ok(), "already-picked command must complete: {ok:?}");

    crate::pi_chat_channel::close_for_session(&fixture.project, &fixture.session);
}

#[tokio::test(flavor = "multi_thread")]
async fn picked_up_delivery_unconfirmed_during_late_rewind_failure_fails_not_paused() {
    let fixture = QueuePauseFixture::new();
    {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
        repo.update_session(
            json!({
                "projectId": fixture.project,
                "sessionId": fixture.session,
                "lifecycleState": "sleeping",
            })
            .as_object()
            .unwrap(),
        )
        .unwrap();
    }
    let prompt = {
        let db = open_gxserver_database(&fixture.state.paths).unwrap();
        enqueue_session_chat_prompt(
            &db,
            &fixture.project,
            &fixture.session,
            "picked up then no answer",
            false,
        )
        .unwrap()
    };

    let entered = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let entered_sender = entered.clone();
    let release_sender = release.clone();
    let sender: SessionChatQueueSender = Arc::new(move |_text, _images| {
        let entered = entered_sender.clone();
        let release = release_sender.clone();
        Box::pin(async move {
            entered.notify_one();
            release.notified().await;
            Err(crate::domain::DomainStateError {
                code: "deliveryUnconfirmed",
                message: "The Native agent took the message but did not confirm delivery. Check the chat before sending again.".to_string(),
            })
        })
    });

    let d_paths = fixture.state.paths.clone();
    let d_server = fixture.state.metadata.server_id.clone();
    let d_project = fixture.project.clone();
    let d_session = fixture.session.clone();
    let d_prompt = prompt.id.clone();
    let deliver_task = tokio::spawn(async move {
        deliver_session_chat_queued_prompt(
            &d_paths,
            &d_server,
            &d_project,
            &d_session,
            &d_prompt,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
    });

    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .expect("delivery must enter sending");

    // Run a detached rewind that fails late while the picked-up send is still awaiting its answer.
    test_response_wait::set(
        &fixture.project,
        &fixture.session,
        Duration::from_millis(100),
    );
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_hook = wakes.clone();
    test_wake::set(&fixture.project, &fixture.session, move || {
        wakes_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });
    let rewind_seen = Arc::new(tokio::sync::Notify::new());
    let rewind_seen_host = rewind_seen.clone();
    let allow_fail = Arc::new(tokio::sync::Notify::new());
    let allow_fail_host = allow_fail.clone();
    let host_state = fixture.state.clone();
    let host_project = fixture.project.clone();
    let host_session = fixture.session.clone();
    let host_wakes = wakes.clone();
    let host = tokio::spawn(async move {
        while host_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        {
            let db = open_gxserver_database(&host_state.paths).unwrap();
            let repo = DomainRepository::new(&db, host_state.metadata.server_id.as_str());
            repo.update_session(
                json!({
                    "projectId": host_project,
                    "sessionId": host_session,
                    "lifecycleState": "running",
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        }
        let reference = json!(format!(
            "{}:{}:{}",
            host_state.metadata.server_id, host_project, host_session
        ));
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": reference,
                "agent": "acp:claude",
                "pid": 12,
                "instance": "i-unconfirmed",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&host_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                if command["kind"] == "rewind" {
                    rewind_seen_host.notify_one();
                    allow_fail_host.notified().await;
                    let ack = json!({
                        "action": "ack",
                        "sessionRef": reference,
                        "id": command["id"],
                        "ok": false,
                        "error": "host refused rewind",
                    });
                    let _ = crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap())
                        .await;
                }
            }
        }
    });

    let gen_before = late_failure_generation(&fixture.project, &fixture.session);
    let body = json!({
        "params": {
            "projectId": fixture.project,
            "sessionId": fixture.session,
            "messageId": "u2",
        }
    });
    let routed = crate::session_chat_rewind::handle_rewind_session_chat_http(
        &fixture.state,
        "/api/rewindSessionChat".to_string(),
        "r-unconfirmed".to_string(),
        &body,
    )
    .await;
    test_response_wait::clear(&fixture.project, &fixture.session);
    assert!(routed.response.status().is_success());

    tokio::time::timeout(Duration::from_secs(5), rewind_seen.notified())
        .await
        .expect("host must receive rewind command");
    allow_fail.notify_one();

    for _ in 0..100 {
        if late_failure_generation(&fixture.project, &fixture.session) != gen_before {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_ne!(
        late_failure_generation(&fixture.project, &fixture.session),
        gen_before
    );

    // The picked-up command gets no answer -> `deliveryUnconfirmed`: must fail with its reason,
    // NOT be put back as queued+paused ("nothing was sent").
    release.notify_one();
    let delivery = deliver_task.await.unwrap().unwrap();
    assert!(!delivery.sent);
    assert!(
        !delivery.held,
        "uncertain delivery must not be held as paused"
    );
    assert!(!delivery.held_for_busy);
    assert!(
        delivery
            .error_message
            .as_deref()
            .unwrap_or_default()
            .contains("did not confirm delivery"),
        "{:?}",
        delivery.error_message
    );

    for _ in 0..80 {
        if !crate::session_chat_rewind::rewind_in_flight(&fixture.project, &fixture.session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    host.abort();
    test_wake::clear(&fixture.project, &fixture.session);
    crate::pi_chat_channel::close_for_session(&fixture.project, &fixture.session);

    let after = fixture.snapshot();
    assert_eq!(after.queue.len(), 1);
    assert_eq!(
        after.queue[0].state,
        crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_FAILED
    );
    assert!(
        !after.queue[0].paused,
        "uncertain delivery must stay failed, not paused: {:?}",
        after.queue[0]
    );
    assert!(
        after.queue[0]
            .error_message
            .as_deref()
            .unwrap_or_default()
            .contains("did not confirm delivery"),
        "{:?}",
        after.queue[0]
    );
    let notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
        &fixture.project,
        &fixture.session,
        None,
    )
    .expect("late rewind failure notice must still show");
    assert!(
        !notice
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("Queued messages were paused"),
        "uncertain delivery must not cause notice to claim nothing was sent: {notice:?}"
    );
    clear_late_failure(&fixture.project, &fixture.session);
}

impl QueuePauseFixture {
    fn call(&self, endpoint: &str, more: Value) -> Result<Value, crate::domain::DomainStateError> {
        let mut params = json!({ "projectId": self.project, "sessionId": self.session });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        handle_session_chat_queue_endpoint(
            &self.state.paths,
            self.state.metadata.server_id.as_str(),
            endpoint,
            params.as_object().unwrap(),
        )
        .map(|result| result.value)
    }

    fn early_pause(&self, name: &str, paused: bool) -> Value {
        self.call(
            "/api/updateSessionChatQueuedPrompt",
            json!({ "sendRequestId": name, "paused": paused }),
        )
        .unwrap()
    }

    fn queue_as(&self, name: &str, text: &str) -> String {
        let queued = self
            .call(
                "/api/queueSessionChatPrompt",
                json!({ "text": text, "sendRequestId": name }),
            )
            .unwrap();
        assert_eq!(queued["prompt"]["sendRequestId"], name);
        queued["prompt"]["id"].as_str().unwrap().to_string()
    }

    /// The scheduler's own delivery, with an agent that is free. Whether the message went out.
    async fn goes_out(&self, prompt_id: &str) -> bool {
        let sender: SessionChatQueueSender = Arc::new(|_, _| Box::pin(async { Ok(()) }));
        deliver_session_chat_queued_prompt(
            &self.state.paths,
            self.state.metadata.server_id.as_str(),
            &self.project,
            &self.session,
            prompt_id,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
        .unwrap()
        .sent
    }
}

/// The user pressed Pause before this gxserver had the message (session_chat_queue_early.rs).
#[tokio::test(flavor = "multi_thread")]
async fn a_message_paused_before_the_server_knew_it_is_never_sent() {
    let fixture = QueuePauseFixture::new();
    // The pause overtakes its message.
    assert_eq!(fixture.early_pause("m1", true)["queue"], json!([]));
    let overtaken = fixture.queue_as("m1", "set aside");
    // The message's own call says it.
    let asked = fixture
        .call(
            "/api/queueSessionChatPrompt",
            json!({ "text": "set aside too", "sendRequestId": "m2", "paused": true }),
        )
        .unwrap()["prompt"]
        .clone();
    assert_eq!(asked["paused"], true);
    // The pause arrives after it, named by the message still.
    let after = fixture.queue_as("m3", "and this");
    fixture.early_pause("m3", true);

    let snap = fixture.snapshot();
    assert!(
        snap.deliverable_head().is_none(),
        "the scheduler finds none"
    );
    assert!(snap.queue.iter().all(|row| row.paused));
    for id in [overtaken.as_str(), asked["id"].as_str().unwrap(), &after] {
        assert!(!fixture.goes_out(id).await);
    }
    assert_eq!(fixture.snapshot().queue.len(), 3);

    // Another message, and one paused and resumed ahead of it, go out as ever.
    fixture.early_pause("m4", true);
    fixture.early_pause("m4", false);
    let resumed = fixture.queue_as("m4", "send this");
    assert!(fixture.goes_out(&resumed).await);
    let other = fixture.queue_as("m5", "and that");
    assert!(fixture.goes_out(&other).await);
}

/// The agent became free in that very moment: the message is claimed for it, but nothing of it was
/// typed yet when the user pressed Pause.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_on_a_message_about_to_be_typed_takes_it_back() {
    let fixture = QueuePauseFixture::new();
    let prompt = fixture.queue_as("m1", "about to go");
    let entered = Arc::new(tokio::sync::Notify::new());
    let typed = Arc::new(AtomicBool::new(false));
    let (entered_sender, typed_sender) = (entered.clone(), typed.clone());
    let paths = fixture.state.paths.clone();
    // As `send.rs` does: it looks at the screen first, and asks again right before it types.
    let sender: SessionChatQueueSender = Arc::new(move |_, _| {
        let (entered, typed, paths) = (entered_sender.clone(), typed_sender.clone(), paths.clone());
        Box::pin(async move {
            entered.notify_one();
            for _ in 0..40 {
                tokio::time::sleep(Duration::from_millis(25)).await;
                if !current_delivery_still_wanted(&paths) {
                    return Err(crate::accounts::continuation::not_ready_error());
                }
            }
            typed.store(true, Ordering::SeqCst);
            Ok(())
        })
    });
    let (paths, server_id) = (
        fixture.state.paths.clone(),
        fixture.state.metadata.server_id.clone(),
    );
    let (project, session, id) = (
        fixture.project.clone(),
        fixture.session.clone(),
        prompt.clone(),
    );
    let delivery = tokio::spawn(async move {
        deliver_session_chat_queued_prompt(
            &paths,
            &server_id,
            &project,
            &session,
            &id,
            &sender,
            SessionChatQueueDeliveryOptions {
                hold_when_composer_missing: false,
                allow_paused: false,
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), entered.notified())
        .await
        .unwrap();
    let body = json!({ "params": { "projectId": fixture.project, "sessionId": fixture.session,
        "sendRequestId": "m1", "paused": true } });
    let answer = crate::session_chat_queue_runtime::handle_session_chat_queue_http(
        &fixture.state,
        "/api/updateSessionChatQueuedPrompt".to_string(),
        "r1".to_string(),
        &body,
    )
    .await;
    assert!(answer.response.status().is_success());
    assert!(!delivery.await.unwrap().unwrap().sent);
    assert!(!typed.load(Ordering::SeqCst), "the agent never got it");
    let row = &fixture.snapshot().queue[0];
    assert!(row.paused && row.state == SESSION_CHAT_QUEUE_STATE_QUEUED);

    // Resumed, it goes out: the pause is over.
    fixture.early_pause("m1", false);
    assert!(fixture.goes_out(&prompt).await);
}

/// Storing the message fails after the pause that waited for it was taken: its next try still finds
/// that pause, and the message has no row by its name meanwhile.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_outlives_a_message_that_could_not_be_stored() {
    let fixture = QueuePauseFixture::new();
    fixture.early_pause("m1", true);
    let db = open_gxserver_database(&fixture.state.paths).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse BEFORE UPDATE OF paused ON session_chat_queued_prompts
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .unwrap();
    let message = json!({ "text": "set aside", "sendRequestId": "m1" });
    assert!(fixture
        .call("/api/queueSessionChatPrompt", message)
        .is_err());
    assert!(fixture.snapshot().queue.is_empty());
    db.execute_batch("DROP TRIGGER refuse;").unwrap();

    let id = fixture.queue_as("m1", "set aside");
    assert!(fixture.snapshot().queue[0].paused);
    assert!(!fixture.goes_out(&id).await);

    // Without a pause before it: one pressed after the failed try waits for the next as well.
    db.execute_batch(
        "CREATE TRIGGER refuse BEFORE UPDATE OF paused ON session_chat_queued_prompts
         BEGIN SELECT RAISE(ABORT, 'refused'); END;",
    )
    .unwrap();
    let asked = json!({ "text": "and this", "sendRequestId": "m2", "paused": true });
    assert!(fixture.call("/api/queueSessionChatPrompt", asked).is_err());
    db.execute_batch("DROP TRIGGER refuse;").unwrap();
    fixture.early_pause("m2", true);
    let next = fixture.queue_as("m2", "and this");
    assert!(!fixture.goes_out(&next).await);
}

/// The agent has the message already: the answer is the queue as it stands, which the chat words as
/// too late, and no refusal.
#[tokio::test(flavor = "multi_thread")]
async fn a_pause_that_came_too_late_answers_with_the_queue() {
    let fixture = QueuePauseFixture::new();
    let gone = fixture.queue_as("m1", "already out");
    assert!(fixture.goes_out(&gone).await);
    let answer = fixture.early_pause("m1", true);
    assert_eq!(answer["queue"], json!([]));
    assert!(answer["queueVersion"].is_u64());

    let going = fixture.queue_as("m2", "going out");
    let db = open_gxserver_database(&fixture.state.paths).unwrap();
    db.execute(
        "UPDATE session_chat_queued_prompts SET state = 'sending' WHERE promptId = ?1",
        [&going],
    )
    .unwrap();
    let answer = fixture.early_pause("m2", true);
    assert_eq!(answer["queue"][0]["state"], "sending");
    assert_eq!(answer["queue"][0]["paused"], false);
}

/// Stash (Q3826): `queueSessionChatPrompt` with `paused: true` stores the row paused immediately
/// (even when the agent is idle), advertises `queuePaused: true` on the snapshot, and never
/// delivers until resumed or sent explicitly.
#[tokio::test(flavor = "multi_thread")]
async fn stashed_message_with_paused_true_never_delivers_and_edit_keeps_images() {
    let fixture = QueuePauseFixture::new();
    let src_image = fixture.state.paths.app_data_dir.join("sample-shot.png");
    std::fs::write(&src_image, b"png-bytes").unwrap();

    let queued = fixture
        .call(
            "/api/queueSessionChatPrompt",
            json!({
                "text": "check screenshot later",
                "paused": true,
                "sendRequestId": "stash-1",
                "imagePaths": [src_image.to_string_lossy()]
            }),
        )
        .unwrap();
    assert_eq!(queued["queuePaused"], true);
    let prompt_id = queued["prompt"]["id"].as_str().unwrap().to_string();
    assert_eq!(queued["queue"][0]["paused"], true);
    assert!(fixture.snapshot().deliverable_head().is_none());
    assert!(!fixture.goes_out(&prompt_id).await);

    // Edit (`edit: true`) keeps a surviving copy of the picture outside `i/queued/<promptId>`.
    let removed = fixture
        .call(
            "/api/removeSessionChatQueuedPrompt",
            json!({ "promptId": prompt_id, "edit": true }),
        )
        .unwrap();
    let returned = removed["prompt"]["imagePaths"][0]
        .as_str()
        .expect("returned image path");
    assert!(
        std::path::Path::new(returned).is_file(),
        "kept image must exist on disk: {returned}"
    );
    assert_eq!(std::fs::read(returned).unwrap(), b"png-bytes");
    assert!(
        !fixture
            .state
            .paths
            .app_data_dir
            .join("i")
            .join("queued")
            .join(&prompt_id)
            .exists(),
        "queued copy cleaned up"
    );
}
