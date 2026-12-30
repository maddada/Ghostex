//! Rewind in a stopped Native chat wakes the agent, waits for its host channel, and then rewinds
//! (GitHub #3118). Messages from before a compaction fail fast without waking the stopped agent.
use super::*;
use crate::session_chat_rewind::native::test_wake;
use crate::session_chat_send_wake::WakeOutcome;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Duration;

struct StoppedNativeChat {
    state: Arc<AppState>,
    project: String,
    session: String,
    transcript: std::path::PathBuf,
    _temp: tempfile::TempDir,
}

impl StoppedNativeChat {
    fn new(rows: &[Value]) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
        let db = open_gxserver_database(&state.paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repo
            .create_project(
                json!({ "name": "Rewind", "path": temp.path() })
                    .as_object()
                    .unwrap(),
            )
            .unwrap()["projectId"]
            .as_str()
            .unwrap()
            .to_string();
        let conversation = uuid::Uuid::new_v4().to_string();
        let transcript = temp.path().join(format!("{conversation}.jsonl"));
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
                    "title": "Sleeping Native Claude",
                    "lifecycleState": "sleeping",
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
            transcript,
            _temp: temp,
        }
    }

    async fn rewind(&self, message_id: &str) -> (axum::http::StatusCode, Value) {
        let body = json!({
            "params": {
                "projectId": self.project,
                "sessionId": self.session,
                "messageId": message_id,
            }
        });
        let routed = crate::session_chat_rewind::handle_rewind_session_chat_http(
            &self.state,
            "/api/rewindSessionChat".to_string(),
            "r1".to_string(),
            &body,
        )
        .await;
        let status = routed.response.status();
        let payload = response_json(routed.response).await;
        (status, payload)
    }
}

impl Drop for StoppedNativeChat {
    fn drop(&mut self) {
        test_wake::clear(&self.project, &self.session);
    }
}

fn user_row(id: &str, parent: Option<&str>, text: &str) -> Value {
    json!({
        "type": "user",
        "uuid": id,
        "parentUuid": parent,
        "isSidechain": false,
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "message": { "role": "user", "content": text },
    })
}

fn assistant_row(id: &str, parent: &str, text: &str) -> Value {
    json!({
        "type": "assistant",
        "uuid": id,
        "parentUuid": parent,
        "isSidechain": false,
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "message": {
            "role": "assistant",
            "model": "claude-opus-5-6",
            "content": [{ "type": "text", "text": text }],
        },
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn rewind_in_stopped_native_claude_chat_wakes_agent_and_rewinds() {
    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_for_hook = wakes.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        wakes_for_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });

    // Simulates the real wake bringing the session to `running` and connecting `acp-host` with `rewind`.
    let rewound_leaves = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let host_leaves = rewound_leaves.clone();
    let host_state = chat.state.clone();
    let host_project = chat.project.clone();
    let host_session = chat.session.clone();
    let host_wakes = wakes.clone();
    let host_task = tokio::spawn(async move {
        while host_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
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
                "pid": 1,
                "instance": "i1",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let answer = crate::pi_chat_channel::dispatch(&host_state, poll.as_object().unwrap())
                .await
                .unwrap();
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                let result = if command["kind"] == "rewind" {
                    let leaf = command["params"]["leafId"].as_str().map(str::to_string);
                    host_leaves.lock().unwrap().push(leaf.clone());
                    json!({ "sessionId": "restarted", "leafId": leaf, "childPid": 123 })
                } else {
                    json!({ "family": "claude", "working": false, "childExited": false })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": reference,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap()).await;
            }
        }
    });

    let (status, payload) = chat.rewind("u2").await;
    host_task.abort();
    assert!(status.is_success(), "{status} {payload}");
    assert_eq!(payload["result"]["ok"], true, "{payload}");
    assert_eq!(payload["result"]["targetMessageId"], "u2");
    assert_eq!(payload["result"]["leafId"], "a1");
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    assert_eq!(
        *rewound_leaves.lock().unwrap(),
        vec![Some("a1".to_string())]
    );
    assert_eq!(
        crate::session_chat_rewind_state::session_chat_pending_rewind(&chat.transcript)
            .and_then(|pending| pending.leaf_id),
        Some("a1".to_string())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rewind_before_compaction_in_stopped_chat_fails_fast_without_waking() {
    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "old prompt"),
        assistant_row("a1", "u1", "old reply"),
        json!({
            "type": "system",
            "subtype": "compact_boundary",
            "uuid": "c1",
            "parentUuid": "a1",
            "isSidechain": false,
            "timestamp": chrono::Utc::now().to_rfc3339(),
        }),
        user_row("u2", Some("c1"), "new prompt"),
        assistant_row("a2", "u2", "new reply"),
    ]);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_for_hook = wakes.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        wakes_for_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });

    let (status, payload) = chat.rewind("u1").await;
    assert!(!status.is_success(), "{payload}");
    assert_eq!(payload["error"], "beforeCompaction", "{payload}");
    assert!(
        payload["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Fork from here"),
        "{payload}"
    );
    assert_eq!(
        wakes.load(Ordering::SeqCst),
        0,
        "an un-rewindable pre-compaction message must not wake a stopped agent"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rewind_reports_wake_failure_when_stopped_agent_cannot_start() {
    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_for_hook = wakes.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        wakes_for_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Failed("zmx could not start".to_string())
    });

    let (status, payload) = chat.rewind("u2").await;
    assert!(!status.is_success(), "{payload}");
    assert_eq!(payload["error"], "sessionNotRunning", "{payload}");
    assert!(
        payload["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Couldn't start Claude Code to rewind"),
        "{payload}"
    );
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn rewind_immediately_after_sleep_clears_stale_channel_and_wakes() {
    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);

    // Simulate a dying pre-sleep host whose channel is still registered and keeps re-polling.
    let old_rewinds = Arc::new(AtomicUsize::new(0));
    let old_rewinds_clone = old_rewinds.clone();
    let old_state = chat.state.clone();
    let old_ref = json!(format!(
        "{}:{}:{}",
        old_state.metadata.server_id, chat.project, chat.session
    ));
    let old_host = tokio::spawn(async move {
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": old_ref,
                "agent": "acp:claude",
                "pid": 1,
                "instance": "i-dying-pre-sleep",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 150,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&old_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                if command["kind"] == "rewind" {
                    old_rewinds_clone.fetch_add(1, Ordering::SeqCst);
                }
                let ack = json!({
                    "action": "ack",
                    "sessionRef": old_ref,
                    "id": command["id"],
                    "ok": true,
                    "result": json!({ "family": "claude", "working": false, "childExited": false }),
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&old_state, ack.as_object().unwrap()).await;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });

    // Wait until the pre-sleep host is registered, then run sleep's own close+ban (as
    // `zmx_http.rs` does on non-declined `/api/sleepSession`), while the dying host keeps polling.
    for _ in 0..100 {
        if crate::acp::channel::live(&chat.project, &chat.session, "rewind").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(crate::acp::channel::live(&chat.project, &chat.session, "rewind").is_some());
    crate::pi_chat_channel::close_and_ban_for_session(&chat.project, &chat.session);
    // Give the dying host a moment to try re-polling; it must stay rejected.
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        crate::acp::channel::live(&chat.project, &chat.session, "rewind").is_none(),
        "banned dying host must not re-register after sleep's close"
    );

    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_for_hook = wakes.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        wakes_for_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });

    let new_rewinds = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let new_rewinds_clone = new_rewinds.clone();
    let new_state = chat.state.clone();
    let new_project = chat.project.clone();
    let new_session = chat.session.clone();
    let new_wakes = wakes.clone();
    let new_host = tokio::spawn(async move {
        while new_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        {
            let db = open_gxserver_database(&new_state.paths).unwrap();
            let repo = DomainRepository::new(&db, new_state.metadata.server_id.as_str());
            repo.update_session(
                json!({
                    "projectId": new_project,
                    "sessionId": new_session,
                    "lifecycleState": "running",
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        }
        let reference = json!(format!(
            "{}:{}:{}",
            new_state.metadata.server_id, new_project, new_session
        ));
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": reference,
                "agent": "acp:claude",
                "pid": 2,
                "instance": "i-fresh-post-wake",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&new_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                let result = if command["kind"] == "rewind" {
                    let leaf = command["params"]["leafId"].as_str().map(str::to_string);
                    new_rewinds_clone.lock().unwrap().push(leaf.clone());
                    json!({ "sessionId": "restarted", "leafId": leaf, "childPid": 456 })
                } else {
                    json!({ "family": "claude", "working": false, "childExited": false })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": reference,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&new_state, ack.as_object().unwrap()).await;
            }
        }
    });

    let (status, payload) = chat.rewind("u2").await;
    old_host.abort();
    new_host.abort();
    assert!(status.is_success(), "{status} {payload}");
    assert_eq!(payload["result"]["ok"], true, "{payload}");
    assert_eq!(payload["result"]["leafId"], "a1");
    assert_eq!(wakes.load(Ordering::SeqCst), 1);
    assert_eq!(
        old_rewinds.load(Ordering::SeqCst),
        0,
        "stale pre-sleep channel must never receive the rewind"
    );
    assert_eq!(*new_rewinds.lock().unwrap(), vec![Some("a1".to_string())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn fresh_host_registered_while_snapshot_was_sleeping_is_not_refused() {
    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);

    // A fresh host registers while the session row in SQLite still says `sleeping` (e.g. a
    // concurrent wake from another send/device is mid-flight).
    let rewinds = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
    let rewinds_clone = rewinds.clone();
    let host_state = chat.state.clone();
    let host_ref = json!(format!(
        "{}:{}:{}",
        host_state.metadata.server_id, chat.project, chat.session
    ));
    let host = tokio::spawn(async move {
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": host_ref,
                "agent": "acp:claude",
                "pid": 3,
                "instance": "i-fresh-concurrent-wake",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 200,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&host_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                let result = if command["kind"] == "rewind" {
                    let leaf = command["params"]["leafId"].as_str().map(str::to_string);
                    rewinds_clone.lock().unwrap().push(leaf.clone());
                    json!({ "sessionId": "restarted", "leafId": leaf, "childPid": 333 })
                } else {
                    json!({ "family": "claude", "working": false, "childExited": false })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": host_ref,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap()).await;
            }
        }
    });

    for _ in 0..100 {
        if crate::acp::channel::live(&chat.project, &chat.session, "rewind").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(crate::acp::channel::live(&chat.project, &chat.session, "rewind").is_some());

    // The wake hook simulates `AlreadyWaking` finishing its DB transition to `running` right
    // after `ensure_connected` forgets (without banning!) the channel; the SAME fresh host
    // reconnects on its next poll and receives the rewind.
    let state_for_wake = chat.state.clone();
    let project_for_wake = chat.project.clone();
    let session_for_wake = chat.session.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        let db = open_gxserver_database(&state_for_wake.paths).unwrap();
        let repo = DomainRepository::new(&db, state_for_wake.metadata.server_id.as_str());
        repo.update_session(
            json!({
                "projectId": project_for_wake,
                "sessionId": session_for_wake,
                "lifecycleState": "running",
            })
            .as_object()
            .unwrap(),
        )
        .unwrap();
        WakeOutcome::AlreadyWaking
    });

    let (status, payload) = chat.rewind("u2").await;
    host.abort();
    assert!(status.is_success(), "{status} {payload}");
    assert_eq!(payload["result"]["ok"], true, "{payload}");
    assert_eq!(payload["result"]["leafId"], "a1");
    assert_eq!(*rewinds.lock().unwrap(), vec![Some("a1".to_string())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn late_host_answer_returns_in_progress_then_adopts_identity_and_keeps_pending_rewind() {
    use crate::session_chat_rewind::native::test_response_wait;

    // 1. Before-first-prompt rewind (`leafId: null`): host answers after the response wait limit,
    //    request returns in time with `inProgress: true`, and the detached task still adopts the
    //    fresh conversation id into SQLite once the host answers.
    let adopt_chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
    ]);
    let fresh_session_id = uuid::Uuid::new_v4().to_string();
    test_response_wait::set(
        &adopt_chat.project,
        &adopt_chat.session,
        Duration::from_millis(150),
    );
    let wakes1 = Arc::new(AtomicUsize::new(0));
    let wakes1_hook = wakes1.clone();
    test_wake::set(&adopt_chat.project, &adopt_chat.session, move || {
        wakes1_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });
    let host1_state = adopt_chat.state.clone();
    let host1_project = adopt_chat.project.clone();
    let host1_session = adopt_chat.session.clone();
    let host1_wakes = wakes1.clone();
    let host1_fresh = fresh_session_id.clone();
    let host1 = tokio::spawn(async move {
        while host1_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        {
            let db = open_gxserver_database(&host1_state.paths).unwrap();
            let repo = DomainRepository::new(&db, host1_state.metadata.server_id.as_str());
            repo.update_session(
                json!({
                    "projectId": host1_project,
                    "sessionId": host1_session,
                    "lifecycleState": "running",
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        }
        let reference = json!(format!(
            "{}:{}:{}",
            host1_state.metadata.server_id, host1_project, host1_session
        ));
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": reference,
                "agent": "acp:claude",
                "pid": 1,
                "instance": "i-late-adopt",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&host1_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                if command["kind"] == "rewind" {
                    tokio::time::sleep(Duration::from_millis(450)).await;
                }
                let result = if command["kind"] == "rewind" {
                    json!({ "sessionId": host1_fresh, "leafId": null, "childPid": 777 })
                } else {
                    json!({ "family": "claude", "working": false, "childExited": false })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": reference,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&host1_state, ack.as_object().unwrap()).await;
            }
        }
    });

    let started = std::time::Instant::now();
    let (status, payload) = adopt_chat.rewind("u1").await;
    let elapsed = started.elapsed();
    test_response_wait::clear(&adopt_chat.project, &adopt_chat.session);
    assert!(status.is_success(), "{status} {payload}");
    assert!(
        elapsed < Duration::from_millis(400),
        "request should return promptly once wait limit hits, took {elapsed:?}"
    );
    assert_eq!(payload["result"]["ok"], true, "{payload}");
    assert_eq!(payload["result"]["inProgress"], true, "{payload}");
    assert!(
        crate::session_chat_rewind::rewind_in_flight(&adopt_chat.project, &adopt_chat.session),
        "detached task must keep RewindInFlightGuard until host finishes"
    );

    let mut adopted = false;
    for _ in 0..80 {
        if !crate::session_chat_rewind::rewind_in_flight(&adopt_chat.project, &adopt_chat.session) {
            let db = open_gxserver_database(&adopt_chat.state.paths).unwrap();
            let repo = DomainRepository::new(&db, adopt_chat.state.metadata.server_id.as_str());
            let row = repo
                .get_session(&adopt_chat.project, &adopt_chat.session)
                .unwrap()
                .unwrap();
            if row["runtimeSettings"]["agentSessionId"].as_str() == Some(fresh_session_id.as_str())
            {
                adopted = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    host1.abort();
    assert!(
        adopted,
        "detached task must adopt the new session id after the HTTP response returned early"
    );

    // 2. Mid-conversation rewind (`leafId: Some("a1")`): late host answer must keep the pending
    //    rewind record intact rather than rolling it back.
    let leaf_chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);
    test_response_wait::set(
        &leaf_chat.project,
        &leaf_chat.session,
        Duration::from_millis(150),
    );
    let wakes2 = Arc::new(AtomicUsize::new(0));
    let wakes2_hook = wakes2.clone();
    test_wake::set(&leaf_chat.project, &leaf_chat.session, move || {
        wakes2_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });
    let host2_state = leaf_chat.state.clone();
    let host2_project = leaf_chat.project.clone();
    let host2_session = leaf_chat.session.clone();
    let host2_wakes = wakes2.clone();
    let host2 = tokio::spawn(async move {
        while host2_wakes.load(Ordering::SeqCst) == 0 {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        {
            let db = open_gxserver_database(&host2_state.paths).unwrap();
            let repo = DomainRepository::new(&db, host2_state.metadata.server_id.as_str());
            repo.update_session(
                json!({
                    "projectId": host2_project,
                    "sessionId": host2_session,
                    "lifecycleState": "running",
                })
                .as_object()
                .unwrap(),
            )
            .unwrap();
        }
        let reference = json!(format!(
            "{}:{}:{}",
            host2_state.metadata.server_id, host2_project, host2_session
        ));
        loop {
            let poll = json!({
                "action": "poll",
                "sessionRef": reference,
                "agent": "acp:claude",
                "pid": 2,
                "instance": "i-late-leaf",
                "version": 1,
                "capabilities": ["state", "send", "rewind"],
                "holdMs": 300,
            });
            let Ok(answer) =
                crate::pi_chat_channel::dispatch(&host2_state, poll.as_object().unwrap()).await
            else {
                break;
            };
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                if command["kind"] == "rewind" {
                    tokio::time::sleep(Duration::from_millis(450)).await;
                }
                let result = if command["kind"] == "rewind" {
                    let leaf = command["params"]["leafId"].as_str().map(str::to_string);
                    json!({ "sessionId": "restarted", "leafId": leaf, "childPid": 888 })
                } else {
                    json!({ "family": "claude", "working": false, "childExited": false })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": reference,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&host2_state, ack.as_object().unwrap()).await;
            }
        }
    });

    let (status2, payload2) = leaf_chat.rewind("u2").await;
    test_response_wait::clear(&leaf_chat.project, &leaf_chat.session);
    assert!(status2.is_success(), "{status2} {payload2}");
    assert_eq!(payload2["result"]["inProgress"], true, "{payload2}");
    for _ in 0..80 {
        if !crate::session_chat_rewind::rewind_in_flight(&leaf_chat.project, &leaf_chat.session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    host2.abort();
    assert!(!crate::session_chat_rewind::rewind_in_flight(
        &leaf_chat.project,
        &leaf_chat.session
    ));
    assert_eq!(
        crate::session_chat_rewind_state::session_chat_pending_rewind(&leaf_chat.transcript)
            .and_then(|pending| pending.leaf_id),
        Some("a1".to_string()),
        "pending rewind must still stand after the detached task finishes"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn late_rewind_failure_pauses_queued_messages_and_shows_notice_without_sending() {
    use crate::session_chat_queue_runtime as queue;
    use crate::session_chat_rewind::native::test_response_wait;

    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);
    test_response_wait::set(&chat.project, &chat.session, Duration::from_millis(150));
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_hook = wakes.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        wakes_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });

    let sent_prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let sent_clone = sent_prompts.clone();
    let rewind_seen = Arc::new(tokio::sync::Notify::new());
    let rewind_seen_host = rewind_seen.clone();
    let allow_fail = Arc::new(tokio::sync::Notify::new());
    let allow_fail_host = allow_fail.clone();
    let host_state = chat.state.clone();
    let host_project = chat.project.clone();
    let host_session = chat.session.clone();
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
                "pid": 4,
                "instance": "i-late-failure",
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
                    continue;
                }
                if command["kind"] == "send" {
                    sent_clone.lock().unwrap().push(
                        command["params"]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    );
                }
                let result = if command["kind"] == "state" {
                    json!({ "family": "claude", "working": false, "childExited": false })
                } else {
                    json!({ "accepted": true })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": reference,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap()).await;
            }
        }
    });

    let (stop_tx, stop_rx) = tokio::sync::broadcast::channel(1);
    queue::SessionChatQueueRuntime::new(
        chat.state.paths.clone(),
        chat.state.metadata.server_id.clone(),
        queue::session_chat_queue_sender_factory(&chat.state),
        crate::session_chat_model_selection::sender(&chat.state),
        queue::session_chat_queue_publisher_factory(&chat.state),
        queue::session_chat_queue_notice_reader(&chat.state),
        queue::session_chat_queue_limit_reader(&chat.state),
        queue::session_chat_queue_composer_reader(&chat.state),
        queue::session_chat_queue_compacting_refresher(&chat.state),
        queue::session_chat_queue_waker(&chat.state),
        queue::session_chat_queue_stuck_notifier(&chat.state),
        queue::session_chat_queue_input_box_reloader(&chat.state),
    )
    .start(stop_rx);

    let (status, payload) = chat.rewind("u2").await;
    test_response_wait::clear(&chat.project, &chat.session);
    assert!(status.is_success(), "{status} {payload}");
    assert_eq!(payload["result"]["inProgress"], true, "{payload}");
    assert!(crate::session_chat_rewind::rewind_in_flight(
        &chat.project,
        &chat.session
    ));

    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        crate::session_chat_queue::enqueue_session_chat_prompt(
            &db,
            &chat.project,
            &chat.session,
            "edited prompt after late rewind",
            true,
        )
        .unwrap();
    }
    queue::kick_session_chat_queue();
    // Wait until the host actually holds the rewind command (and give the scheduler a moment to
    // tick while the rewind is in flight) before failing the rewind so load never makes the host
    // fail before enqueue commits.
    tokio::time::timeout(Duration::from_secs(5), rewind_seen.notified())
        .await
        .expect("host must receive rewind command");
    tokio::time::sleep(Duration::from_millis(100)).await;
    allow_fail.notify_one();

    for _ in 0..80 {
        if !crate::session_chat_rewind::rewind_in_flight(&chat.project, &chat.session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!crate::session_chat_rewind::rewind_in_flight(
        &chat.project,
        &chat.session
    ));

    tokio::time::sleep(Duration::from_millis(2200)).await;
    let _ = stop_tx.send(());
    host.abort();

    assert!(
        sent_prompts.lock().unwrap().is_empty(),
        "queued message must never be sent after a late rewind failure: {:?}",
        sent_prompts.lock().unwrap()
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let snapshot = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db,
        &chat.project,
        &chat.session,
    );
    assert_eq!(snapshot.queue.len(), 1);
    assert!(
        snapshot.queue[0].paused,
        "queued prompt must be paused after late rewind failure: {:?}",
        snapshot.queue[0]
    );
    assert!(!snapshot.queue[0].startup_send);
    assert_eq!(snapshot.queue[0].wait_label.as_deref(), Some("Paused"));
    assert!(snapshot.queue[0].send_now);
    let notice = crate::session_chat_notice::resolve_session_chat_terminal_notice(
        &chat.project,
        &chat.session,
        None,
    )
    .expect("chat notice must explain the late rewind failure");
    assert!(
        notice
            .detail
            .as_deref()
            .unwrap_or_default()
            .contains("Queued messages were paused"),
        "{notice:?}"
    );
    // Dismissing with the notice's `detected_at` clears it across all clients.
    let dismiss_params = json!({
        "projectId": chat.project,
        "sessionId": chat.session,
        "actionId": crate::session_chat_agent_restart::ACTION_DISMISS_AGENT_NOTE,
        "noticeDetectedAt": notice.detected_at,
    });
    crate::session_chat_agent_restart::restart(&chat.state, dismiss_params.as_object().unwrap())
        .await
        .unwrap();
    assert!(
        crate::session_chat_notice::resolve_session_chat_terminal_notice(
            &chat.project,
            &chat.session,
            None,
        )
        .is_none(),
        "dismissAgentNote with matching detectedAt must clear the late rewind failure notice"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn late_rewind_failure_pauses_sending_row_and_never_reaches_host() {
    use crate::session_chat_queue_runtime as queue;
    use crate::session_chat_rewind::native::test_response_wait;

    let chat = StoppedNativeChat::new(&[
        user_row("u1", None, "first prompt"),
        assistant_row("a1", "u1", "first reply"),
        user_row("u2", Some("a1"), "second prompt"),
        assistant_row("a2", "u2", "second reply"),
    ]);
    test_response_wait::set(&chat.project, &chat.session, Duration::from_millis(150));
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_hook = wakes.clone();
    test_wake::set(&chat.project, &chat.session, move || {
        wakes_hook.fetch_add(1, Ordering::SeqCst);
        WakeOutcome::Woke
    });

    let sent_prompts = Arc::new(Mutex::new(Vec::<String>::new()));
    let sent_clone = sent_prompts.clone();
    let rewind_seen = Arc::new(tokio::sync::Notify::new());
    let rewind_seen_host = rewind_seen.clone();
    let allow_fail = Arc::new(tokio::sync::Notify::new());
    let allow_fail_host = allow_fail.clone();
    let host_state = chat.state.clone();
    let host_project = chat.project.clone();
    let host_session = chat.session.clone();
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
                "pid": 5,
                "instance": "i-late-sending",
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
                    continue;
                }
                if command["kind"] == "send" {
                    sent_clone.lock().unwrap().push(
                        command["params"]["text"]
                            .as_str()
                            .unwrap_or_default()
                            .to_string(),
                    );
                }
                let result = if command["kind"] == "state" {
                    json!({ "family": "claude", "working": false, "childExited": false })
                } else {
                    json!({ "accepted": true })
                };
                let ack = json!({
                    "action": "ack",
                    "sessionRef": reference,
                    "id": command["id"],
                    "ok": true,
                    "result": result,
                });
                let _ =
                    crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap()).await;
            }
        }
    });

    let failure_gen_before =
        crate::session_chat_rewind::native::late_failure_generation(&chat.project, &chat.session);
    let (status, payload) = chat.rewind("u2").await;
    test_response_wait::clear(&chat.project, &chat.session);
    assert!(status.is_success(), "{status} {payload}");
    assert_eq!(payload["result"]["inProgress"], true, "{payload}");

    // Enqueue a message and put it into `state = 'sending'` to simulate an in-flight delivery try
    // running at the exact instant the host refuses the late rewind.
    let prompt_id = {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let prompt = crate::session_chat_queue::enqueue_session_chat_prompt(
            &db,
            &chat.project,
            &chat.session,
            "in-flight sending prompt during late failure",
            true,
        )
        .unwrap();
        db.execute(
            "UPDATE session_chat_queued_prompts SET state = 'sending' WHERE promptId = ?1",
            rusqlite::params![prompt.id],
        )
        .unwrap();
        prompt.id
    };

    tokio::time::timeout(Duration::from_secs(5), rewind_seen.notified())
        .await
        .expect("host must receive rewind command");
    allow_fail.notify_one();

    // Wait until the late-failure handler starts waiting for `sending` to settle, then verify:
    // 1) `RewindInFlightGuard` stays held while the row is `sending`,
    // 2) the `sending` row is NEVER marked or shown as paused while still `sending`, and
    // 3) once the delivery aborts back to `queued`, the late-failure handler pauses it before
    //    dropping the guard.
    for _ in 0..100 {
        if crate::session_chat_rewind::native::late_failure_generation(&chat.project, &chat.session)
            != failure_gen_before
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_ne!(
        crate::session_chat_rewind::native::late_failure_generation(&chat.project, &chat.session),
        failure_gen_before,
        "late failure generation must advance before pausing"
    );
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        crate::session_chat_rewind::rewind_in_flight(&chat.project, &chat.session),
        "RewindInFlightGuard must stay held while a sending row is still settling"
    );
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let db_paused: bool = db
            .query_row(
                "SELECT paused FROM session_chat_queued_prompts WHERE promptId = ?1",
                rusqlite::params![prompt_id],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            !db_paused,
            "a sending row must never be marked paused while still sending"
        );
        let snap = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db,
            &chat.project,
            &chat.session,
        );
        assert_eq!(snap.queue.len(), 1);
        assert!(!snap.queue[0].paused);
        assert_ne!(snap.queue[0].wait_label.as_deref(), Some("Paused"));
        // Simulate the delivery returning the row to `queued` after seeing `rewind_in_flight`.
        db.execute(
            "UPDATE session_chat_queued_prompts SET state = 'queued', errorMessage = NULL WHERE promptId = ?1 AND state = 'sending'",
            rusqlite::params![prompt_id],
        )
        .unwrap();
    }

    for _ in 0..120 {
        if !crate::session_chat_rewind::rewind_in_flight(&chat.project, &chat.session) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!crate::session_chat_rewind::rewind_in_flight(
        &chat.project,
        &chat.session
    ));

    // Start the real queue runtime after the guard drops and verify the paused row never sends.
    let (stop_tx, stop_rx) = tokio::sync::broadcast::channel(1);
    queue::SessionChatQueueRuntime::new(
        chat.state.paths.clone(),
        chat.state.metadata.server_id.clone(),
        queue::session_chat_queue_sender_factory(&chat.state),
        crate::session_chat_model_selection::sender(&chat.state),
        queue::session_chat_queue_publisher_factory(&chat.state),
        queue::session_chat_queue_notice_reader(&chat.state),
        queue::session_chat_queue_limit_reader(&chat.state),
        queue::session_chat_queue_composer_reader(&chat.state),
        queue::session_chat_queue_compacting_refresher(&chat.state),
        queue::session_chat_queue_waker(&chat.state),
        queue::session_chat_queue_stuck_notifier(&chat.state),
        queue::session_chat_queue_input_box_reloader(&chat.state),
    )
    .start(stop_rx);
    queue::kick_session_chat_queue();
    tokio::time::sleep(Duration::from_millis(2200)).await;
    let _ = stop_tx.send(());
    host.abort();

    assert!(
        sent_prompts.lock().unwrap().is_empty(),
        "sending row must end paused and never reach host: {:?}",
        sent_prompts.lock().unwrap()
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let snapshot = crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db,
        &chat.project,
        &chat.session,
    );
    assert_eq!(snapshot.queue.len(), 1);
    assert_eq!(
        snapshot.queue[0].state,
        crate::session_chat_queue::SESSION_CHAT_QUEUE_STATE_QUEUED
    );
    assert!(
        snapshot.queue[0].paused,
        "previously sending row must end paused: {:?}",
        snapshot.queue[0]
    );
    assert!(!snapshot.queue[0].startup_send);
    assert_eq!(snapshot.queue[0].wait_label.as_deref(), Some("Paused"));
    assert!(snapshot.queue[0].send_now);
    crate::session_chat_rewind::native::clear_late_failure(&chat.project, &chat.session);
}
