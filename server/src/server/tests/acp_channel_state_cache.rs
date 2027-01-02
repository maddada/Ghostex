//! Targeted unit and integration tests for Fix 1 (W113):
//! - `acp::channel::channel_state` short-TTL caching + single-flight coalescing
//! - 0 ms status-change staleness across working, waiting/approval, question open, turn end,
//!   options change, errors, and exit/disconnect
//! - Generation-safe invalidation when a transition lands mid-flight
//! - `/api/agentChatChannel` channel-secret gate security parity without DB hits on valid ACP posts
//! - `coordinator_compaction` deduplicated `channel_state` reads per coordinator tick
//! - `session_chat_fleet_status` accuracy for Native ACP sessions (subagents, working, waiting,
//!   question open) without zmx `/proc` or 512-row PTY captures.

use super::*;
use crate::security::SessionRole;
use std::io::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

struct StandInHost {
    state_json: Arc<Mutex<Value>>,
    state_delay: Arc<Mutex<Duration>>,
    state_ipc_count: Arc<AtomicU64>,
    state_gate: Arc<
        Mutex<
            Option<(
                tokio::sync::oneshot::Sender<()>,
                tokio::sync::oneshot::Receiver<()>,
            )>,
        >,
    >,
    project_id: String,
    session_id: String,
    session_ref: String,
    session_token: String,
    channel_secret: String,
    instance: String,
    task: tokio::task::JoinHandle<()>,
}

impl StandInHost {
    async fn open(
        state: &Arc<AppState>,
        project_id: &str,
        session_id: &str,
        agent: &'static str,
        initial_state: Value,
    ) -> Self {
        let state_json = Arc::new(Mutex::new(initial_state));
        let state_delay = Arc::new(Mutex::new(Duration::ZERO));
        let state_ipc_count = Arc::new(AtomicU64::new(0));
        let state_gate: Arc<
            Mutex<
                Option<(
                    tokio::sync::oneshot::Sender<()>,
                    tokio::sync::oneshot::Receiver<()>,
                )>,
            >,
        > = Arc::new(Mutex::new(None));

        let session_ref = format!("{}:{}:{}", state.metadata.server_id, project_id, session_id);
        let session_token =
            state
                .security
                .session_tokens
                .mint_session(project_id, session_id, SessionRole::Agent);
        let channel_secret =
            crate::acp::channel::channel_secret_for_token(&state.auth_token, &session_token)
                .unwrap();
        let instance = format!("test-inst-{}", uuid::Uuid::new_v4());

        let (reconcile_done_tx, reconcile_done_rx) = tokio::sync::oneshot::channel::<()>();
        let startup_reconcile = Arc::new(Mutex::new(Some(reconcile_done_tx)));

        let app = state.clone();
        let state_ref = state_json.clone();
        let delay_ref = state_delay.clone();
        let count_ref = state_ipc_count.clone();
        let gate_ref = state_gate.clone();
        let reconcile_ref = startup_reconcile.clone();
        let sref = session_ref.clone();
        let tok = session_token.clone();
        let secret = channel_secret.clone();
        let inst = instance.clone();
        let pid = std::process::id() as i64;

        let task = tokio::spawn(async move {
            loop {
                let resp = route_http(
                    app.clone(),
                    rpc_request(
                        "/api/agentChatChannel",
                        &tok,
                        json!({
                            "params": {
                                "action": "poll",
                                "sessionRef": sref,
                                "agent": format!("acp:{agent}"),
                                "pid": pid,
                                "instance": inst,
                                "version": 1,
                                "capabilities": ["state", "send", "approve", "answer_question", "abort", "model", "mode"],
                                "holdMs": 500,
                                "channelSecret": secret,
                            }
                        }),
                    ),
                    "standin-poll".to_string(),
                )
                .await;
                if resp.response.status() != StatusCode::OK {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    continue;
                }
                let body = response_json(resp.response).await;
                let commands = body
                    .pointer("/result/commands")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for command in commands {
                    let kind = command["kind"].as_str().unwrap_or_default().to_string();
                    let cmd_id = command["id"].as_str().unwrap_or_default().to_string();
                    let app_ack = app.clone();
                    let state_ref = state_ref.clone();
                    let delay_ref = delay_ref.clone();
                    let count_ref = count_ref.clone();
                    let gate_ref = gate_ref.clone();
                    let reconcile_ref = reconcile_ref.clone();
                    let sref_ack = sref.clone();
                    let tok_ack = tok.clone();
                    let secret_ack = secret.clone();
                    tokio::spawn(async move {
                        if kind == "state" {
                            let reconcile_tx = reconcile_ref.lock().unwrap().take();
                            if let Some(reconcile_tx) = reconcile_tx {
                                // Absorb the single startup `reconcile_live_host_activity` probe
                                // spawned on `pi_chat_channel::poll` (`newly_registered`). Returning
                                // `ok: false` makes `reconcile_live_host_activity` exit immediately
                                // without spawning the detached `[0, 150, 1850, 4000]ms`
                                // `schedule_session_chat_option_redetect` loop, so exact IPC count
                                // assertions and gated probes never race background timers.
                                let _ = route_http(
                                    app_ack,
                                    rpc_request(
                                        "/api/agentChatChannel",
                                        &tok_ack,
                                        json!({
                                            "params": {
                                                "action": "ack",
                                                "sessionRef": sref_ack,
                                                "id": cmd_id,
                                                "ok": false,
                                                "error": "stand-in harness absorbed startup reconcile probe",
                                                "channelSecret": secret_ack,
                                            }
                                        }),
                                    ),
                                    "standin-ack-reconcile".to_string(),
                                )
                                .await;
                                let _ = reconcile_tx.send(());
                                return;
                            }
                        }
                        let result = match kind.as_str() {
                            "state" => {
                                count_ref.fetch_add(1, Ordering::SeqCst);
                                let delay = *delay_ref.lock().unwrap();
                                if !delay.is_zero() {
                                    tokio::time::sleep(delay).await;
                                }
                                let snapshot_before_gate = state_ref.lock().unwrap().clone();
                                let gate = gate_ref.lock().unwrap().take();
                                if let Some((entered_tx, release_rx)) = gate {
                                    let _ = entered_tx.send(());
                                    let _ = release_rx.await;
                                    snapshot_before_gate
                                } else {
                                    state_ref.lock().unwrap().clone()
                                }
                            }
                            "approve" => {
                                let mut s = state_ref.lock().unwrap();
                                s["pendingPermission"] = Value::Null;
                                s["pendingPermissionCount"] = json!(0);
                                s["working"] = json!(true);
                                json!({ "accepted": true })
                            }
                            "answer_question" => {
                                let mut s = state_ref.lock().unwrap();
                                s["pendingPermission"] = Value::Null;
                                s["pendingPermissionCount"] = json!(0);
                                s["working"] = json!(true);
                                json!({ "accepted": true })
                            }
                            "send" => {
                                let mut s = state_ref.lock().unwrap();
                                s["working"] = json!(true);
                                json!({ "accepted": true })
                            }
                            _ => json!({ "accepted": true }),
                        };
                        let _ = route_http(
                            app_ack,
                            rpc_request(
                                "/api/agentChatChannel",
                                &tok_ack,
                                json!({
                                    "params": {
                                        "action": "ack",
                                        "sessionRef": sref_ack,
                                        "id": cmd_id,
                                        "ok": true,
                                        "result": result,
                                        "channelSecret": secret_ack,
                                    }
                                }),
                            ),
                            "standin-ack".to_string(),
                        )
                        .await;
                    });
                }
            }
        });

        let started = Instant::now();
        while crate::acp::channel::live(project_id, session_id, "state").is_none() {
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "stand-in host never became live"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // Deterministically synchronize on the one-shot startup `reconcile_live_host_activity`
        // probe (150ms delay) instead of using a blind sleep. Because the harness absorbs it with
        // `ok: false`, `reconcile_live_host_activity` returns early without spawning the detached
        // `schedule_session_chat_option_redetect` probe loop.
        tokio::time::timeout(Duration::from_secs(10), reconcile_done_rx)
            .await
            .expect("startup reconcile_live_host_activity probe did not arrive")
            .expect("startup reconcile channel dropped");
        // Clear any `in_flight` slot owned by the absorbed reconcile probe before its blocking
        // worker finishes unwinding so the test starts with a quiescent cache and zero IPCs.
        crate::acp::channel::invalidate_channel_state(project_id, session_id);
        state_ipc_count.store(0, Ordering::SeqCst);

        Self {
            state_json,
            state_delay,
            state_ipc_count,
            state_gate,
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
            session_ref,
            session_token,
            channel_secret,
            instance,
            task,
        }
    }

    fn set_state(&self, value: Value) {
        *self.state_json.lock().unwrap() = value;
    }

    fn ipc_count(&self) -> u64 {
        self.state_ipc_count.load(Ordering::SeqCst)
    }

    fn reset_ipc_count(&self) {
        self.state_ipc_count.store(0, Ordering::SeqCst);
    }

    async fn close_via_http(&self, state: &Arc<AppState>) {
        self.task.abort();
        let resp = route_http(
            state.clone(),
            rpc_request(
                "/api/agentChatChannel",
                &self.session_token,
                json!({
                    "params": {
                        "action": "close",
                        "sessionRef": self.session_ref,
                        "instance": self.instance,
                        "channelSecret": self.channel_secret,
                    }
                }),
            ),
            "standin-close".to_string(),
        )
        .await;
        assert_eq!(resp.response.status(), StatusCode::OK);
    }
}

impl Drop for StandInHost {
    fn drop(&mut self) {
        self.task.abort();
        crate::pi_chat_channel::close_for_session(&self.project_id, &self.session_id);
    }
}

fn create_acp_session(
    state: &AppState,
    temp: &tempfile::TempDir,
    agent: &str,
    non_cli: bool,
) -> (String, String, std::path::PathBuf) {
    let db = open_gxserver_database(&state.paths).unwrap();
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_id = repo
        .create_project(
            json!({ "name": "CacheTest", "path": temp.path() })
                .as_object()
                .unwrap(),
        )
        .unwrap()["projectId"]
        .as_str()
        .unwrap()
        .to_string();
    let conv_id = uuid::Uuid::new_v4().to_string();
    let transcript = temp.path().join(format!("{conv_id}.jsonl"));
    std::fs::write(
        &transcript,
        "{\"type\":\"user\",\"timestamp\":\"2026-12-27T10:00:00.000Z\",\"uuid\":\"u1\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
    )
    .unwrap();
    let mut runtime = json!({
        "agentName": agent,
        "agentActivity": { "activity": "idle" },
        "agentSessionId": conv_id,
        "agentSessionPath": transcript,
        "firstPrompt": "hi",
        "hasConversation": true,
    });
    if non_cli {
        runtime["nonCliMode"] = json!(true);
        runtime["acpMode"] = json!(true);
        runtime["acpFamily"] = json!(agent);
    }
    let session_id = repo
        .create_session(
            json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": agent,
                "title": "Cache test chat",
                "lifecycleState": "running",
                "runtimeSettings": runtime,
            })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    (project_id, session_id, transcript)
}

fn post_hook(state: &AppState, project_id: &str, session_id: &str, mut params: Map<String, Value>) {
    params.insert("projectId".into(), json!(project_id));
    params.insert("sessionId".into(), json!(session_id));
    params.insert("agentName".into(), json!("claude"));
    params.insert(
        "timestamp".into(),
        json!(chrono::Utc::now().timestamp_millis()),
    );
    let routed = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/ingestAgentHookEvent".to_string(),
        format!("hook-{}", uuid::Uuid::new_v4()),
        params,
    );
    assert_eq!(routed.response.status(), StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn channel_state_caches_and_coalesces_concurrent_misses() {
    let temp = tempfile::tempdir().unwrap();
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (project_id, session_id, _) = create_acp_session(&state, &temp, "claude", true);

    let host = StandInHost::open(
        &state,
        &project_id,
        &session_id,
        "claude",
        json!({
            "family": "claude",
            "working": false,
            "childExited": false,
            "model": "claude-sonnet-4-6",
            "pendingPermission": Value::Null,
            "pendingPermissionCount": 0,
        }),
    )
    .await;

    // Introduce a 50ms host reply latency so 8 concurrent callers truly overlap in-flight.
    *host.state_delay.lock().unwrap() = Duration::from_millis(50);

    let barrier = Arc::new(std::sync::Barrier::new(8));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let pid = project_id.clone();
        let sid = session_id.clone();
        let b = barrier.clone();
        handles.push(tokio::task::spawn_blocking(move || {
            b.wait();
            crate::acp::channel::channel_state(&pid, &sid)
        }));
    }
    for h in handles {
        let snap = h
            .await
            .unwrap()
            .expect("expected cached/coalesced snapshot");
        assert_eq!(snap["model"], "claude-sonnet-4-6");
    }
    assert_eq!(
        host.ipc_count(),
        1,
        "8 concurrent misses must coalesce into a single in-flight state probe"
    );

    // 20 sequential follow-up reads inside the TTL must all serve from cache (0 extra IPCs).
    let (pid, sid) = (project_id.clone(), session_id.clone());
    tokio::task::spawn_blocking(move || {
        for _ in 0..20 {
            let snap = crate::acp::channel::channel_state(&pid, &sid).unwrap();
            assert_eq!(snap["working"], false);
        }
    })
    .await
    .unwrap();
    assert_eq!(
        host.ipc_count(),
        1,
        "steady-state reads within TTL must hit cache without IPC"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn channel_state_reflects_all_status_transitions_with_zero_staleness() {
    let temp = tempfile::tempdir().unwrap();
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (project_id, session_id, _) = create_acp_session(&state, &temp, "claude", true);

    let base = || {
        json!({
            "family": "claude",
            "working": false,
            "childExited": false,
            "model": "claude-sonnet-4-6",
            "pendingPermission": Value::Null,
            "pendingPermissionCount": 0,
            "authError": Value::Null,
        })
    };
    let host = StandInHost::open(&state, &project_id, &session_id, "claude", base()).await;

    let read_state = |pid: &str, sid: &str| {
        let (pid, sid) = (pid.to_string(), sid.to_string());
        tokio::task::spawn_blocking(move || crate::acp::channel::channel_state(&pid, &sid))
    };

    // Prime cache (idle).
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(snap["working"], false);
    assert_eq!(host.ipc_count(), 1);

    // Confirm warm cache hit.
    let _ = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(host.ipc_count(), 1);

    // 1. Transition to `working` via hook (`UserPromptSubmit`) -> 0 ms staleness!
    let mut working_state = base();
    working_state["working"] = json!(true);
    host.set_state(working_state.clone());
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({ "eventName": "UserPromptSubmit", "status": "working" })
            .as_object()
            .unwrap()
            .clone(),
    );
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(
        snap["working"], true,
        "transition to working must be visible immediately with active cache"
    );
    let ipc_after_working = host.ipc_count();
    assert!(
        ipc_after_working >= 2,
        "invalidation must trigger a fresh host probe"
    );
    let _ = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(
        host.ipc_count(),
        ipc_after_working,
        "follow-up read right after working transition must hit cache"
    );

    // 2. Transition to approval pending (`waiting`) via hook (`PermissionRequest`) -> 0 ms staleness!
    let mut approval_state = working_state.clone();
    approval_state["pendingPermission"] = json!({
        "kind": "approval",
        "tool": "Bash",
        "summary": "cargo test",
        "toolUseId": "toolu_appr_1",
    });
    approval_state["pendingPermissionCount"] = json!(1);
    host.set_state(approval_state);
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({
            "eventName": "PermissionRequest",
            "status": "attention",
            "toolName": "Bash",
            "toolInput": { "command": "cargo test" },
            "toolUseId": "toolu_appr_1",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(snap["pendingPermission"]["kind"], "approval");
    assert_eq!(snap["pendingPermissionCount"], 1);

    // 3. Approval answered via `acp::channel::answer_permission` -> 0 ms staleness!
    crate::acp::channel::answer_permission(
        &project_id,
        &session_id,
        "allow",
        None,
        Some("toolu_appr_1"),
        None,
        None,
    )
    .await
    .unwrap();
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert!(
        snap["pendingPermission"].is_null(),
        "clearing approval via answer_permission must invalidate cache immediately"
    );
    assert_eq!(snap["working"], true);

    // 4. Transition to `question open` via hook (`PermissionRequest` / `AskUserQuestion`) -> 0 ms!
    let mut question_state = working_state.clone();
    question_state["pendingPermission"] = json!({
        "kind": "question",
        "toolUseId": "toolu_q_1",
        "questions": [{
            "header": "Mode",
            "question": "Which option?",
            "options": [{ "label": "Fast" }, { "label": "Thorough" }],
        }],
    });
    question_state["pendingPermissionCount"] = json!(1);
    host.set_state(question_state);
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({
            "eventName": "PermissionRequest",
            "status": "attention",
            "toolName": "AskUserQuestion",
            "toolInput": {
                "questions": [{
                    "header": "Mode",
                    "question": "Which option?",
                    "options": [{ "label": "Fast" }, { "label": "Thorough" }],
                }]
            },
            "toolUseId": "toolu_q_1",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(snap["pendingPermission"]["kind"], "question");

    // 5. Question answered via `acp::channel::answer_question` -> 0 ms staleness!
    crate::acp::channel::answer_question(
        &project_id,
        &session_id,
        &[json!({ "questionIndex": 0, "optionIndex": 0 })],
        Some("toolu_q_1"),
    )
    .await
    .unwrap();
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert!(snap["pendingPermission"].is_null());

    // 6. Transition to `waiting/idle` (turn end `Stop`) -> 0 ms staleness!
    host.set_state(base());
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({ "eventName": "Stop", "status": "idle" })
            .as_object()
            .unwrap()
            .clone(),
    );
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(snap["working"], false);

    // 7. Model change via `optionsChanged` -> 0 ms staleness!
    let mut new_model = base();
    new_model["model"] = json!("claude-opus-4-6");
    host.set_state(new_model);
    let opt_resp = route_http(
        state.clone(),
        rpc_request(
            "/api/agentChatChannel",
            &host.session_token,
            json!({
                "params": {
                    "action": "optionsChanged",
                    "sessionRef": host.session_ref,
                    "family": "claude",
                    "channelSecret": host.channel_secret,
                }
            }),
        ),
        "opt-changed".to_string(),
    )
    .await;
    assert_eq!(opt_resp.response.status(), StatusCode::OK);
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(snap["model"], "claude-opus-4-6");

    // 8. Error (`StopFailure` + `authError`) -> 0 ms staleness!
    let mut err_state = base();
    err_state["authError"] = json!("OAuth token expired");
    host.set_state(err_state);
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({ "eventName": "StopFailure", "status": "idle", "stopError": "authentication_failed" })
            .as_object()
            .unwrap()
            .clone(),
    );
    let snap = read_state(&project_id, &session_id).await.unwrap().unwrap();
    assert_eq!(snap["authError"], "OAuth token expired");

    // 9. Exit / channel close -> 0 ms staleness (returns None immediately, never cached)!
    host.close_via_http(&state).await;
    let snap = read_state(&project_id, &session_id).await.unwrap();
    assert!(
        snap.is_none(),
        "closed/exited host must immediately return None from channel_state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn channel_state_invalidation_during_in_flight_probe_never_caches_stale_snapshot() {
    let temp = tempfile::tempdir().unwrap();
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (project_id, session_id, _) = create_acp_session(&state, &temp, "claude", true);

    let host = StandInHost::open(
        &state,
        &project_id,
        &session_id,
        "claude",
        json!({
            "family": "claude",
            "working": false,
            "childExited": false,
        }),
    )
    .await;

    // Prime `SESSION_TITLE_CACHE` once and clear `channel_state` so `post_hook`'s title warm-up
    // hits the title cache and leaves `channel_state` empty when `stale_probe` finishes below.
    let (pid_prime, sid_prime) = (project_id.clone(), session_id.clone());
    let primed = tokio::task::spawn_blocking(move || {
        crate::acp::channel::channel_state(&pid_prime, &sid_prime)
    })
    .await
    .unwrap()
    .expect("expected initial state snapshot");
    assert_eq!(primed["working"], false);
    crate::acp::channel::invalidate_channel_state(&project_id, &session_id);
    host.reset_ipc_count();

    // Gate the first `"state"` probe inside the host so it stays in-flight holding `working: false`.
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    *host.state_gate.lock().unwrap() = Some((entered_tx, release_rx));

    let pid_a = project_id.clone();
    let sid_a = session_id.clone();
    let stale_probe =
        tokio::task::spawn_blocking(move || crate::acp::channel::channel_state(&pid_a, &sid_a));

    // Wait until the stale probe has captured `working: false` inside the host.
    tokio::time::timeout(Duration::from_secs(3), entered_rx)
        .await
        .expect("probe should reach host")
        .unwrap();

    // Now the host transitions to `working: true` and fires `/api/ingestAgentHookEvent`,
    // bumping the cache generation while `stale_probe` is still in-flight!
    host.set_state(json!({
        "family": "claude",
        "working": true,
        "childExited": false,
    }));
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({ "eventName": "UserPromptSubmit", "status": "working" })
            .as_object()
            .unwrap()
            .clone(),
    );

    // Release the stale probe, wait for it to return its pre-transition snapshot (`working: false`).
    let _ = release_tx.send(());
    let stale_result = stale_probe.await.unwrap().unwrap();
    assert_eq!(stale_result["working"], false);

    // Because generation advanced while `stale_probe` was in-flight, its stale snapshot must NOT
    // have been stored in cache: the very next caller must fetch fresh `working: true`!
    let pid_b = project_id.clone();
    let sid_b = session_id.clone();
    let fresh_result =
        tokio::task::spawn_blocking(move || crate::acp::channel::channel_state(&pid_b, &sid_b))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        fresh_result["working"], true,
        "stale in-flight probe must not poison cache after invalidation"
    );
    assert!(
        host.ipc_count() >= 2,
        "post-invalidation read must issue a fresh probe after stale in-flight completes"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn agent_chat_channel_auth_gate_preserves_security_without_eager_db_hit() {
    let temp = tempfile::tempdir().unwrap();
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (acp_pid, acp_sid, _) = create_acp_session(&state, &temp, "claude", true);
    let (pi_pid, pi_sid, _) = create_acp_session(&state, &temp, "pi", false);

    let acp_ref = format!("{}:{acp_pid}:{acp_sid}", state.metadata.server_id);
    let acp_token =
        state
            .security
            .session_tokens
            .mint_session(&acp_pid, &acp_sid, SessionRole::Agent);
    let acp_secret =
        crate::acp::channel::channel_secret_for_token(&state.auth_token, &acp_token).unwrap();

    // 1. Impersonating an ACP session WITHOUT channelSecret (even with non-`acp:` agent name and
    //    no live channel) MUST still be rejected via the spawn_blocking DB fallback.
    let resp = route_http(
        state.clone(),
        rpc_request(
            "/api/agentChatChannel",
            &acp_token,
            json!({
                "params": {
                    "action": "ack",
                    "sessionRef": acp_ref,
                    "agent": "pi",
                    "id": "fake-1",
                    "ok": true,
                    "result": {},
                }
            }),
        ),
        "impersonate-stored".to_string(),
    )
    .await;
    assert_eq!(resp.response.status(), StatusCode::FORBIDDEN);

    // 2. Impersonating an ACP session with wrong channelSecret -> 403.
    let resp = route_http(
        state.clone(),
        rpc_request(
            "/api/agentChatChannel",
            &acp_token,
            json!({
                "params": {
                    "action": "ack",
                    "sessionRef": acp_ref,
                    "agent": "acp:claude",
                    "id": "fake-2",
                    "ok": true,
                    "result": {},
                    "channelSecret": "gxacp_wrong",
                }
            }),
        ),
        "impersonate-wrong-secret".to_string(),
    )
    .await;
    assert_eq!(resp.response.status(), StatusCode::FORBIDDEN);

    // 3. Valid ACP host request with channelSecret -> 200 OK.
    let resp = route_http(
        state.clone(),
        rpc_request(
            "/api/agentChatChannel",
            &acp_token,
            json!({
                "params": {
                    "action": "ack",
                    "sessionRef": acp_ref,
                    "agent": "acp:claude",
                    "id": "ok-1",
                    "ok": true,
                    "result": {},
                    "channelSecret": acp_secret,
                }
            }),
        ),
        "valid-acp".to_string(),
    )
    .await;
    assert_eq!(resp.response.status(), StatusCode::OK);

    // 4. Genuine non-ACP (Pi) session without channelSecret -> 200 OK.
    let pi_ref = format!("{}:{pi_pid}:{pi_sid}", state.metadata.server_id);
    let pi_token = state
        .security
        .session_tokens
        .mint_session(&pi_pid, &pi_sid, SessionRole::Agent);
    let resp = route_http(
        state.clone(),
        rpc_request(
            "/api/agentChatChannel",
            &pi_token,
            json!({
                "params": {
                    "action": "ack",
                    "sessionRef": pi_ref,
                    "agent": "pi",
                    "id": "pi-ok",
                    "ok": true,
                    "result": {},
                }
            }),
        ),
        "valid-pi".to_string(),
    )
    .await;
    assert_eq!(resp.response.status(), StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn coordinator_compaction_deduplicates_channel_state_per_tick() {
    let temp = tempfile::tempdir().unwrap();
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (project_id, session_id, _) = create_acp_session(&state, &temp, "claude", true);

    // Enable idle compaction so the tick runs both `coordinator_is_compacting` and
    // `coordinator_is_idle`.
    let settings_path = state
        .paths
        .app_config_dir
        .join("native-sidebar-settings.json");
    std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
    std::fs::write(
        &settings_path,
        serde_json::to_string(&json!({
            "claudeIdleCompaction": true,
            "claudeCodeIdleCompactAbove": 200_000,
        }))
        .unwrap(),
    )
    .unwrap();

    let host = StandInHost::open(
        &state,
        &project_id,
        &session_id,
        "claude",
        json!({
            "family": "claude",
            "working": false,
            "compacting": false,
            "childExited": false,
        }),
    )
    .await;

    host.reset_ipc_count();
    crate::acp::channel::invalidate_channel_state(&project_id, &session_id);

    let state_tick = state.clone();
    let coord = vec![crate::coordinators::CoordinatorKeyLifecycle {
        key: (project_id.clone(), session_id.clone()),
        lifecycle_state: Some("running".to_string()),
    }];
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state_tick.paths).unwrap();
        let repo = DomainRepository::new(&db, state_tick.metadata.server_id.as_str());
        let mut tracker =
            crate::server::coordinator_compaction::CoordinatorCompactionTracker::default();
        let mut gates = HashMap::new();
        let in_flight = HashSet::new();
        let retry = HashMap::new();
        let now_iso = crate::presentation::now_iso();
        let mut cache = crate::coordinators::TickSessionCache::new(&db, &repo);
        let _ = tracker.tick(
            &state_tick,
            &db,
            &repo,
            &coord,
            &mut cache,
            &mut gates,
            &in_flight,
            &retry,
            false,
            1_700_000_000_000,
            &now_iso,
        );
    })
    .await
    .unwrap();

    assert_eq!(
        host.ipc_count(),
        1,
        "a single coordinator compaction tick must issue at most 1 channel_state probe (not 3-4)"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_acp_fleet_status_reports_subagent_working_waiting_and_question_state() {
    let temp = tempfile::tempdir().unwrap();
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (project_id, session_id, transcript) = create_acp_session(&state, &temp, "claude", true);

    // Open the stand-in host first; `StandInHost::open` absorbs startup reconcile so no detached
    // option-redetect timer runs in the background while we drive fleet status transitions below.
    let host = StandInHost::open(
        &state,
        &project_id,
        &session_id,
        "claude",
        json!({
            "family": "claude",
            "working": false,
            "childPid": std::process::id() as i64,
            "childExited": false,
            "pendingPermission": Value::Null,
            "pendingPermissionCount": 0,
        }),
    )
    .await;

    // Write a live async subagent launch into the Native Claude transcript with a timestamp
    // strictly after this process started so `read_claude_fleet` counts it as active.
    let now_rfc3339 = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let launch_row = json!({
        "type": "assistant",
        "timestamp": now_rfc3339,
        "message": {
            "content": [{
                "type": "tool_use",
                "id": "toolu_sub_1",
                "name": "Agent",
                "input": { "name": "researcher", "description": "Inspect hotspots" }
            }]
        }
    });
    let launched_row = json!({
        "type": "user",
        "timestamp": now_rfc3339,
        "message": {
            "content": [{ "type": "tool_result", "tool_use_id": "toolu_sub_1" }]
        },
        "toolUseResult": {
            "status": "async_launched",
            "agentId": "subagent_fix1",
            "description": "Inspect hotspots"
        }
    });
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap()
        .write_all(format!("{launch_row}\n{launched_row}\n").as_bytes())
        .unwrap();

    // Seed a stale option cache entry so `refresh_fleet_status` runs and updates
    // `entry.value.fleet` without skipping via `SESSION_CHAT_OPTION_CACHE_TTL`.
    let observer_key = crate::server::session_observer_key(&project_id, &session_id);
    let run_fleet_refresh = |state: Arc<AppState>, key: String| async move {
        tokio::task::spawn_blocking(move || {
            {
                let mut cache = state.session_chat_option_cache.lock().unwrap();
                cache.insert(
                    key,
                    crate::session_chat_options::SessionChatOptionCacheEntry {
                        fetched_at: Instant::now() - Duration::from_secs(10),
                        projected_compacting: None,
                        projected_fleet: None,
                        projected_monitor: None,
                        projected_screen_approval: None,
                        unpublished_screen_approval: None,
                        model_grace_started: None,
                        retired_notice: None,
                        value: crate::session_chat_options::SessionChatTerminalDetection::default(),
                    },
                );
            }
            crate::session_chat_fleet_status::refresh_fleet_status_once_for_test(&state);
        })
        .await
        .unwrap();
    };

    // Run fleet status refresh (skips zmx `/proc` + 512-row PTY capture for Native ACP,
    // resolves childPid via `native_host_child` + cached `channel_state`).
    run_fleet_refresh(state.clone(), observer_key.clone()).await;

    let fleet = state
        .session_chat_option_cache
        .lock()
        .unwrap()
        .get(&observer_key)
        .and_then(|entry| entry.value.fleet.clone())
        .expect("Native ACP fleet status must detect working subagent without zmx PTY capture");
    assert!(fleet.is_working());
    assert_eq!(fleet.agents.len(), 1);
    assert_eq!(fleet.agents[0].name, "researcher");

    let read_activity = || {
        let db = open_gxserver_database(&state.paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let row = repo.get_session(&project_id, &session_id).unwrap().unwrap();
        let act = crate::presentation::presentation_activity(&row, &crate::presentation::now_iso());
        let fleet_detected =
            crate::session_chat_compacting::session_chat_fleet_detected_at(&row).is_some();
        let prompt = crate::agents::session_chat_prompt_setting(&row)
            .and_then(|s| crate::session_chat::parse_stored_session_chat_prompt(&s));
        (act, fleet_detected, prompt)
    };
    // Active subagent must project `working` into presentation even while the lead is idle
    // (CDXC:SessionStatus 2026-09-28).
    let (act, fleet_detected, _) = read_activity();
    assert!(fleet_detected);
    assert_eq!(act, "working");

    // Finish the subagent in the transcript and verify fleet status clears `is_working()` and
    // `sessionChatFleetDetectedAt`.
    let finished_at = (chrono::Utc::now() + chrono::Duration::seconds(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let completed_row = json!({
        "type": "user",
        "timestamp": finished_at,
        "origin": { "kind": "task-notification" },
        "message": {
            "content": "<task-notification><task-id>subagent_fix1</task-id><status>completed</status></task-notification>"
        }
    });
    std::fs::OpenOptions::new()
        .append(true)
        .open(&transcript)
        .unwrap()
        .write_all(format!("{completed_row}\n").as_bytes())
        .unwrap();

    let mut cleared = false;
    for _ in 0..5 {
        run_fleet_refresh(state.clone(), observer_key.clone()).await;
        let fleet_after = state
            .session_chat_option_cache
            .lock()
            .unwrap()
            .get(&observer_key)
            .and_then(|entry| entry.value.fleet.clone());
        let (_, fleet_detected, _) = read_activity();
        if fleet_after.as_ref().is_none_or(|f| !f.is_working()) && !fleet_detected {
            cleared = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        cleared,
        "completed Native ACP subagent must clear working fleet state"
    );

    // Verify Native ACP lead status transitions (`working` -> waiting approval -> question open)
    // remain accurate end-to-end.
    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({ "eventName": "UserPromptSubmit", "status": "working" })
            .as_object()
            .unwrap()
            .clone(),
    );
    let (act, _, _) = read_activity();
    assert_eq!(act, "working");

    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({
            "eventName": "PermissionRequest",
            "status": "attention",
            "toolName": "Bash",
            "toolInput": { "command": "ls" },
            "toolUseId": "toolu_fleet_appr",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let (act, _, prompt) = read_activity();
    assert_eq!(act, "attention");
    assert!(matches!(
        prompt,
        Some(crate::session_chat::SessionChatInteractivePrompt::Approval { .. })
    ));

    post_hook(
        &state,
        &project_id,
        &session_id,
        json!({
            "eventName": "PermissionRequest",
            "status": "attention",
            "toolName": "AskUserQuestion",
            "toolInput": {
                "questions": [{
                    "header": "Pick",
                    "question": "Proceed?",
                    "options": [{ "label": "Yes" }, { "label": "No" }],
                }]
            },
            "toolUseId": "toolu_fleet_q",
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    let (act, _, prompt) = read_activity();
    assert_eq!(act, "attention");
    assert!(matches!(
        prompt,
        Some(crate::session_chat::SessionChatInteractivePrompt::Question { .. })
    ));
    drop(host);
}

/// A Native host outlives a gxserver update, and one started before keeps the secret it was given
/// then. That one ends with the session's next real start, and so does the present one.
#[test]
fn a_hosts_channel_secret_lasts_until_its_session_really_starts_again() {
    use crate::acp::channel::{channel_secret_for_token, verify_channel_secret};
    use sha2::{Digest, Sha256};

    let temp = tempfile::tempdir().unwrap();
    let auth_dir = temp.path().join("gxserver/auth");
    std::fs::create_dir_all(&auth_dir).unwrap();
    std::fs::write(
        crate::security::persist::security_file(&auth_dir),
        r#"{"version":1,"sessionTokens":[{"token":"gxs_older","projectId":"P1","sessionId":"G1","role":"agent"}]}"#,
    )
    .unwrap();
    let security = crate::security::SecurityState::load(&auth_dir, "S1").unwrap();
    let older = format!(
        "gxacp_{}",
        hex::encode(Sha256::digest(
            b"ghostex-acp-channel-v1\0main-token\0P1\0G1"
        ))
    );
    let opens = |secret: &str| {
        verify_channel_secret(
            "main-token",
            &security.session_tokens,
            "P1",
            "G1",
            Some(secret),
        )
    };
    // An account switch starts a new host in the older session, with a secret made the new way.
    let switched = channel_secret_for_token("main-token", "gxs_older").unwrap();
    assert!(opens(&older) && opens(&switched));

    let start = || {
        let token = security
            .renew_session_token("P1", "G1", SessionRole::Agent, false)
            .unwrap();
        channel_secret_for_token("main-token", &token).unwrap()
    };
    let first = start();
    assert!(opens(&first) && !opens(&older) && !opens(&switched));
    let second = start();
    assert!(opens(&second) && !opens(&first));

    security.revoke_session_token("P1", "G1");
    assert!(!opens(&second) && !opens(&older));
}
