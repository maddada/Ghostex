//! Synthetic 64-chat benchmark for Fix 1 (W113) CPU hotspots:
//! 1. `/api/agentChatChannel` `session_is_acp_in_db` on Tokio async workers
//! 2. `acp::channel::channel_state` uncached polls + single-flight coalescing
//! 3. `coordinator_compaction` back-to-back `channel_state` calls
//! 4. `session_chat_fleet_status` zmx `/proc` + 512-row PTY captures on Native ACP sessions

use super::*;
use crate::security::SessionRole;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[cfg(unix)]
fn rusage_cpu_secs(who: libc::c_int) -> f64 {
    unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        if libc::getrusage(who, &mut usage) != 0 {
            return 0.0;
        }
        let user = usage.ru_utime.tv_sec as f64 + usage.ru_utime.tv_usec as f64 / 1_000_000.0;
        let sys = usage.ru_stime.tv_sec as f64 + usage.ru_stime.tv_usec as f64 / 1_000_000.0;
        user + sys
    }
}

#[cfg(not(unix))]
fn rusage_cpu_secs(_who: i32) -> f64 {
    0.0
}

fn self_cpu_secs() -> f64 {
    #[cfg(unix)]
    {
        rusage_cpu_secs(libc::RUSAGE_SELF)
    }
    #[cfg(not(unix))]
    {
        0.0
    }
}

fn children_cpu_secs() -> f64 {
    #[cfg(unix)]
    {
        rusage_cpu_secs(libc::RUSAGE_CHILDREN)
    }
    #[cfg(not(unix))]
    {
        0.0
    }
}

struct BenchSession {
    project_id: String,
    session_id: String,
    agent: &'static str,
    session_ref: String,
    session_token: String,
    channel_secret: String,
}

async fn setup_64_stand_in_chats(
    temp: &tempfile::TempDir,
) -> (
    Arc<AppState>,
    Vec<BenchSession>,
    Arc<AtomicU64>,
    Arc<AtomicU64>,
    Vec<tokio::task::JoinHandle<()>>,
) {
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).unwrap();
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_id = repo
        .create_project(
            json!({ "name": "Bench64", "path": temp.path() })
                .as_object()
                .unwrap(),
        )
        .unwrap()["projectId"]
        .as_str()
        .unwrap()
        .to_string();

    // Enable idle compaction so coordinator_compaction exercises its full path.
    let shared_settings_path = state
        .paths
        .app_config_dir
        .join("native-sidebar-settings.json");
    if let Some(parent) = shared_settings_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(
        &shared_settings_path,
        serde_json::to_string(&json!({
            "claudeIdleCompaction": true,
            "claudeCodeIdleCompactAbove": 200_000,
        }))
        .unwrap(),
    );

    let mut sessions = Vec::with_capacity(64);
    for idx in 0..64 {
        let agent: &'static str = if idx < 48 { "claude" } else { "codex" };
        let conv_id = uuid::Uuid::new_v4().to_string();
        let transcript = temp.path().join(format!("{agent}-{idx}-{conv_id}.jsonl"));
        std::fs::write(
            &transcript,
            format!(
                "{{\"type\":\"user\",\"timestamp\":\"2026-12-27T10:00:00.000Z\",\"uuid\":\"u-{idx}\",\"message\":{{\"role\":\"user\",\"content\":\"hello\"}}}}\n"
            ),
        )
        .unwrap();
        let created = repo
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": agent,
                    "title": format!("Stand-in {agent} {idx}"),
                    "lifecycleState": "running",
                    "runtimeSettings": {
                        "agentName": agent,
                        "agentActivity": { "activity": "idle" },
                        "nonCliMode": true,
                        "acpMode": true,
                        "acpFamily": agent,
                        "agentSessionId": conv_id,
                        "agentSessionPath": transcript,
                        "firstPrompt": "hello",
                        "hasConversation": true,
                    },
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap();
        let session_id = created["sessionId"].as_str().unwrap().to_string();
        let session_ref = format!("{}:{}:{}", state.metadata.server_id, project_id, session_id);
        let session_token = state.security.session_tokens.mint_session(
            &project_id,
            &session_id,
            SessionRole::Agent,
        );
        let channel_secret = crate::acp::channel::channel_secret_for_session(
            &state.auth_token,
            &project_id,
            &session_id,
        )
        .unwrap();
        sessions.push(BenchSession {
            project_id: project_id.clone(),
            session_id,
            agent,
            session_ref,
            session_token,
            channel_secret,
        });
    }

    let state_ipc_count = Arc::new(AtomicU64::new(0));
    let http_post_count = Arc::new(AtomicU64::new(0));
    let mut host_tasks = Vec::with_capacity(sessions.len());

    for (idx, sess) in sessions.iter().enumerate() {
        let state = state.clone();
        let session_ref = sess.session_ref.clone();
        let session_token = sess.session_token.clone();
        let channel_secret = sess.channel_secret.clone();
        let agent = sess.agent;
        let state_ipc_count = state_ipc_count.clone();
        let http_post_count = http_post_count.clone();
        let instance = format!("bench-inst-{idx}");
        let pid = std::process::id() as i64;
        host_tasks.push(tokio::spawn(async move {
            loop {
                http_post_count.fetch_add(1, Ordering::Relaxed);
                let poll = route_http(
                    state.clone(),
                    rpc_request(
                        "/api/agentChatChannel",
                        &session_token,
                        json!({
                            "params": {
                                "action": "poll",
                                "sessionRef": session_ref,
                                "agent": format!("acp:{agent}"),
                                "pid": pid,
                                "instance": instance,
                                "version": 1,
                                "capabilities": ["state", "send", "approve", "answer_question", "abort", "model", "mode"],
                                "holdMs": 1000,
                                "channelSecret": channel_secret,
                            }
                        }),
                    ),
                    format!("bench-poll-{idx}"),
                )
                .await;
                let body = response_json(poll.response).await;
                let commands = body
                    .pointer("/result/commands")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for command in commands {
                    let kind = command["kind"].as_str().unwrap_or_default();
                    let result = if kind == "state" {
                        state_ipc_count.fetch_add(1, Ordering::Relaxed);
                        json!({
                            "family": agent,
                            "working": false,
                            "compacting": false,
                            "childPid": pid,
                            "childExited": false,
                            "nativeSessionId": format!("native-{idx}"),
                            "approvalLevel": "auto",
                            "mode": "auto",
                            "modeLabel": "Auto",
                            "model": if agent == "claude" { "claude-sonnet-4-6" } else { "gpt-5.4" },
                            "effort": "high",
                            "pendingPermission": Value::Null,
                            "pendingPermissionCount": 0,
                            "liveActivity": Value::Null,
                            "lastEventAtMs": 1_700_000_000_000i64,
                            "sessionTitle": format!("Stand-in {agent} {idx}"),
                        })
                    } else {
                        json!({ "accepted": true })
                    };
                    http_post_count.fetch_add(1, Ordering::Relaxed);
                    let _ = route_http(
                        state.clone(),
                        rpc_request(
                            "/api/agentChatChannel",
                            &session_token,
                            json!({
                                "params": {
                                    "action": "ack",
                                    "sessionRef": session_ref,
                                    "id": command["id"],
                                    "ok": true,
                                    "result": result,
                                    "channelSecret": channel_secret,
                                }
                            }),
                        ),
                        format!("bench-ack-{idx}"),
                    )
                    .await;
                }
            }
        }));
    }

    // Wait until all 64 stand-in ACP hosts are live and past initial channel-open reconcile.
    let wait_start = Instant::now();
    loop {
        let live_count = sessions
            .iter()
            .filter(|s| crate::acp::channel::live(&s.project_id, &s.session_id, "state").is_some())
            .count();
        if live_count == sessions.len() {
            break;
        }
        assert!(
            wait_start.elapsed() < Duration::from_secs(15),
            "only {live_count}/{} hosts became live",
            sessions.len()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;

    (
        state,
        sessions,
        state_ipc_count,
        http_post_count,
        host_tasks,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "benchmark: 64 stand-in Native ACP chats CPU & latency benchmark for Fix 1 (W113)"]
async fn bench_64_stand_in_acp_chats_cpu_hotspots() {
    let temp = tempfile::tempdir().unwrap();
    let (state, sessions, state_ipc_count, http_post_count, host_tasks) =
        setup_64_stand_in_chats(&temp).await;

    // -------------------------------------------------------------------------
    // 1. Paced m7-arch steady-state workload: 64 chats, 5 seconds, ~140 calls/s
    //    across 4 concurrent blocking poller threads (simulating compaction,
    //    stall/idle_wait, option detection, sweeps).
    // -------------------------------------------------------------------------
    let ipc_before = state_ipc_count.load(Ordering::Relaxed);
    let posts_before = http_post_count.load(Ordering::Relaxed);
    let wall_start = Instant::now();
    let cpu_before = self_cpu_secs();

    let stop = Arc::new(AtomicBool::new(false));
    let keys: Arc<Vec<(String, String)>> = Arc::new(
        sessions
            .iter()
            .map(|s| (s.project_id.clone(), s.session_id.clone()))
            .collect(),
    );
    let mut pollers = Vec::new();
    for worker in 0..4usize {
        let stop = stop.clone();
        let keys = keys.clone();
        pollers.push(tokio::task::spawn_blocking(move || {
            let mut latencies_us = Vec::new();
            let mut idx = worker * 16;
            while !stop.load(Ordering::Relaxed) {
                let (pid, sid) = &keys[idx % keys.len()];
                idx = idx.wrapping_add(1);
                let t0 = Instant::now();
                let res = crate::acp::channel::channel_state(pid, sid);
                let us = t0.elapsed().as_micros() as u64;
                assert!(res.is_some(), "expected live channel_state for {pid}:{sid}");
                latencies_us.push(us);
                // Pace each of 4 workers at ~35 calls/s => ~140 channel_state calls/s total.
                std::thread::sleep(Duration::from_millis(28));
            }
            latencies_us
        }));
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    stop.store(true, Ordering::Relaxed);
    let mut all_lat_us = Vec::new();
    for handle in pollers {
        all_lat_us.extend(handle.await.unwrap());
    }
    let wall_s = wall_start.elapsed().as_secs_f64();
    let cpu_s = self_cpu_secs() - cpu_before;
    let ipc_delta = state_ipc_count.load(Ordering::Relaxed) - ipc_before;
    let posts_delta = http_post_count.load(Ordering::Relaxed) - posts_before;
    all_lat_us.sort_unstable();
    let total_calls = all_lat_us.len();
    let avg_us = all_lat_us.iter().sum::<u64>() as f64 / total_calls.max(1) as f64;
    let p50_us = all_lat_us.get(total_calls / 2).copied().unwrap_or(0);
    let p95_us = all_lat_us
        .get((total_calls * 95) / 100)
        .copied()
        .unwrap_or(0);
    println!(
        "BENCH_STEADY_64CHATS wall_s={wall_s:.3} self_cpu_s={cpu_s:.4} self_cores={:.4} calls={total_calls} calls_per_s={:.1} ipc_state_calls={ipc_delta} ipc_per_s={:.1} http_posts={posts_delta} posts_per_s={:.1} lat_avg_us={avg_us:.1} lat_p50_us={p50_us} lat_p95_us={p95_us}",
        cpu_s / wall_s,
        total_calls as f64 / wall_s,
        ipc_delta as f64 / wall_s,
        posts_delta as f64 / wall_s,
    );

    // -------------------------------------------------------------------------
    // 2. Concurrent burst / single-flight coalescing: 8 threads x 320 calls
    //    across 64 chats back-to-back (2,560 calls total).
    // -------------------------------------------------------------------------
    let ipc_before = state_ipc_count.load(Ordering::Relaxed);
    let posts_before = http_post_count.load(Ordering::Relaxed);
    let wall_start = Instant::now();
    let cpu_before = self_cpu_secs();
    let mut burst_handles = Vec::new();
    for worker in 0..8usize {
        let keys = keys.clone();
        burst_handles.push(tokio::task::spawn_blocking(move || {
            let mut lats = Vec::with_capacity(320);
            for i in 0..320usize {
                let (pid, sid) = &keys[(i + worker) % keys.len()];
                let t0 = Instant::now();
                let res = crate::acp::channel::channel_state(pid, sid);
                assert!(res.is_some());
                lats.push(t0.elapsed().as_micros() as u64);
            }
            lats
        }));
    }
    let mut burst_lats = Vec::new();
    for h in burst_handles {
        burst_lats.extend(h.await.unwrap());
    }
    let wall_s = wall_start.elapsed().as_secs_f64();
    let cpu_s = self_cpu_secs() - cpu_before;
    let ipc_delta = state_ipc_count.load(Ordering::Relaxed) - ipc_before;
    let posts_delta = http_post_count.load(Ordering::Relaxed) - posts_before;
    burst_lats.sort_unstable();
    let avg_us = burst_lats.iter().sum::<u64>() as f64 / burst_lats.len().max(1) as f64;
    let p95_us = burst_lats
        .get((burst_lats.len() * 95) / 100)
        .copied()
        .unwrap_or(0);
    println!(
        "BENCH_BURST_2560 wall_s={wall_s:.4} self_cpu_s={cpu_s:.4} self_cores={:.4} ipc_state_calls={ipc_delta} http_posts={posts_delta} lat_avg_us={avg_us:.1} lat_p95_us={p95_us}",
        cpu_s / wall_s,
    );

    // -------------------------------------------------------------------------
    // 3. Hotspot 1 isolated: 1,000 authenticated ACP `/api/agentChatChannel`
    //    POSTs through `route_http` with `Principal::Session` + `channelSecret`.
    // -------------------------------------------------------------------------
    let wall_start = Instant::now();
    let cpu_before = self_cpu_secs();
    for i in 0..1_000usize {
        let sess = &sessions[i % sessions.len()];
        let resp = route_http(
            state.clone(),
            rpc_request(
                "/api/agentChatChannel",
                &sess.session_token,
                json!({
                    "params": {
                        "action": "ack",
                        "sessionRef": sess.session_ref,
                        "id": format!("noop-{i}"),
                        "ok": true,
                        "result": {},
                        "channelSecret": sess.channel_secret,
                    }
                }),
            ),
            format!("auth-bench-{i}"),
        )
        .await;
        assert_eq!(resp.response.status(), StatusCode::OK);
    }
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
    let cpu_ms = (self_cpu_secs() - cpu_before) * 1000.0;
    println!(
        "BENCH_AUTH_GATE_1000 wall_ms={wall_ms:.2} self_cpu_ms={cpu_ms:.2} us_per_post={:.1}",
        (wall_ms * 1000.0) / 1000.0,
    );

    // -------------------------------------------------------------------------
    // 4. Hotspot 3 isolated: CoordinatorCompactionTracker::tick across 16
    //    Native ACP coordinators (first 16 chats), 10 back-to-back ticks.
    // -------------------------------------------------------------------------
    let coord_keys: Vec<crate::coordinators::CoordinatorKeyLifecycle> = sessions[..16]
        .iter()
        .map(|s| crate::coordinators::CoordinatorKeyLifecycle {
            key: (s.project_id.clone(), s.session_id.clone()),
            lifecycle_state: Some("running".to_string()),
        })
        .collect();
    let ipc_before = state_ipc_count.load(Ordering::Relaxed);
    let wall_start = Instant::now();
    let cpu_before = self_cpu_secs();
    let state_for_coord = state.clone();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state_for_coord.paths).unwrap();
        let repo = DomainRepository::new(&db, state_for_coord.metadata.server_id.as_str());
        let mut tracker =
            crate::server::coordinator_compaction::CoordinatorCompactionTracker::default();
        let mut gates = HashMap::new();
        let in_flight = HashSet::new();
        let retry = HashMap::new();
        let now_iso = crate::presentation::now_iso();
        for tick in 0..10i64 {
            let mut session_cache = crate::coordinators::TickSessionCache::new(&db, &repo);
            let _ = tracker.tick(
                &state_for_coord,
                &db,
                &repo,
                &coord_keys,
                &mut session_cache,
                &mut gates,
                &in_flight,
                &retry,
                false,
                1_700_000_000_000 + tick * 1_000,
                &now_iso,
            );
        }
    })
    .await
    .unwrap();
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
    let cpu_ms = (self_cpu_secs() - cpu_before) * 1000.0;
    let ipc_delta = state_ipc_count.load(Ordering::Relaxed) - ipc_before;
    println!(
        "BENCH_COORD_COMPACTION_16x10 wall_ms={wall_ms:.2} self_cpu_ms={cpu_ms:.2} ipc_state_calls={ipc_delta} ipc_per_coord_tick={:.2}",
        ipc_delta as f64 / 160.0,
    );

    // -------------------------------------------------------------------------
    // 5. Hotspot 4 isolated: session_chat_fleet_status across all 64 running
    //    Native ACP sessions (48 Claude + 16 Codex), 5 full refresh passes.
    // -------------------------------------------------------------------------
    let wall_start = Instant::now();
    let self_before = self_cpu_secs();
    let child_before = children_cpu_secs();
    let state_for_fleet = state.clone();
    tokio::task::spawn_blocking(move || {
        for _ in 0..5 {
            if let Ok(mut cache) = state_for_fleet.session_chat_option_cache.lock() {
                cache.clear();
            }
            crate::session_chat_fleet_status::refresh_fleet_status_once_for_test(&state_for_fleet);
        }
    })
    .await
    .unwrap();
    let wall_ms = wall_start.elapsed().as_secs_f64() * 1000.0;
    let self_ms = (self_cpu_secs() - self_before) * 1000.0;
    let child_ms = (children_cpu_secs() - child_before) * 1000.0;
    println!(
        "BENCH_FLEET_STATUS_64x5 wall_ms={wall_ms:.2} self_cpu_ms={self_ms:.2} child_cpu_ms={child_ms:.2} total_cpu_ms={:.2}",
        self_ms + child_ms,
    );

    for task in host_tasks {
        task.abort();
    }
    for sess in &sessions {
        crate::pi_chat_channel::close_for_session(&sess.project_id, &sess.session_id);
    }
}
