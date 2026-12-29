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

#[test]
fn host_rewind_timeout_keeps_wake_plus_rewind_under_client_limits() {
    use crate::session_chat_rewind::native::host_rewind_timeout;
    assert_eq!(host_rewind_timeout(Duration::ZERO), Duration::from_secs(55));
    assert_eq!(
        host_rewind_timeout(Duration::from_secs(20)),
        Duration::from_secs(35)
    );
    assert_eq!(
        host_rewind_timeout(Duration::from_secs(60)),
        Duration::from_secs(1)
    );
}
