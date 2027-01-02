//! Benchmarks and tests for `/api/events?stream=sessionsList` and slim `/api/readPresentationSnapshot`.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::{
    body::Body,
    extract::State,
    http::{Request, Response},
    routing::any,
    Router,
};
use rusqlite::{params, TransactionBehavior};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message as WsMessage;

use super::*;
use crate::constants::GXSERVER_PROTOCOL_VERSION;
use crate::paths::get_gxserver_paths;
use crate::storage::open_gxserver_database;

type WsClient =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

struct SecretCancelGuard(String);

impl Drop for SecretCancelGuard {
    fn drop(&mut self) {
        let _ = crate::secret_requests::cancel(&self.0);
    }
}

#[derive(Default)]
struct HttpCounters {
    requests: AtomicU64,
    response_bytes: AtomicU64,
    read_presentation_snapshot_calls: AtomicU64,
}

#[derive(Clone)]
struct BenchServerState {
    app: Arc<AppState>,
    counters: Arc<HttpCounters>,
}

async fn counted_http_fallback(
    State(bench): State<BenchServerState>,
    request: Request<Body>,
) -> Response<Body> {
    let path = request.uri().path().to_string();
    bench.counters.requests.fetch_add(1, Ordering::AcqRel);
    if path == "/api/readPresentationSnapshot" {
        bench
            .counters
            .read_presentation_snapshot_calls
            .fetch_add(1, Ordering::AcqRel);
    }
    let response = super::super::http_dispatch::handle_http_request(bench.app, request)
        .await
        .expect("infallible");
    let (parts, body) = response.into_parts();
    let bytes = to_bytes(body, usize::MAX).await.unwrap_or_default();
    bench
        .counters
        .response_bytes
        .fetch_add(bytes.len() as u64, Ordering::AcqRel);
    Response::from_parts(parts, Body::from(bytes))
}

async fn start_counted_server(state: Arc<AppState>) -> (SocketAddr, Arc<HttpCounters>) {
    let counters = Arc::new(HttpCounters::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("local_addr");
    let bench_state = BenchServerState {
        app: state.clone(),
        counters: counters.clone(),
    };
    let app = Router::new()
        .route("/api/events", any(handle_events))
        .with_state(state)
        .fallback(any(counted_http_fallback).with_state(bench_state));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    (addr, counters)
}

async fn connect_sessions_list(addr: SocketAddr, token: &str, extra_query: &str) -> WsClient {
    let url = format!(
        "ws://{addr}/api/events?authToken={token}&protocolVersion={GXSERVER_PROTOCOL_VERSION}&stream=sessionsList{extra_query}"
    );
    tokio_tungstenite::connect_async(url)
        .await
        .expect("ws connect")
        .0
}

async fn next_json_frame(client: &mut WsClient, wait: Duration) -> Option<Value> {
    let deadline = Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let item = tokio::time::timeout(remaining, client.next())
            .await
            .ok()??;
        if let Ok(WsMessage::Text(text)) = item {
            let value: Value = serde_json::from_str(text.as_str()).expect("json frame");
            return Some(value);
        }
    }
}

#[cfg(unix)]
fn process_cpu_us() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    let rc = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if rc != 0 {
        return 0;
    }
    let usage = unsafe { usage.assume_init() };
    let user = (usage.ru_utime.tv_sec as u64) * 1_000_000 + (usage.ru_utime.tv_usec as u64);
    let sys = (usage.ru_stime.tv_sec as u64) * 1_000_000 + (usage.ru_stime.tv_usec as u64);
    user + sys
}

#[cfg(not(unix))]
fn process_cpu_us() -> u64 {
    0
}

fn seed_realistic_64_chat_fixture(
    state: &AppState,
    root: &Path,
) -> (Vec<String>, Vec<(String, String)>) {
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let fake_icon_b64 = format!(
        "data:image/png;base64,{}",
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk".repeat(100)
    );
    let first_prompt =
        "Investigate sessions_list_stream CPU profile and eliminate loopback HTTP polling. "
            .repeat(15);

    let mut project_ids = Vec::new();
    let mut active_sessions = Vec::new();
    let db = open_gxserver_database(&state.paths).expect("open db");
    let tx = rusqlite::Transaction::new_unchecked(&db, TransactionBehavior::Immediate)
        .expect("begin tx");

    for p in 0..12usize {
        let pid = format!("P-bench-{p:02}");
        let pdir = root.join(format!("proj-{p:02}"));
        std::fs::create_dir_all(&pdir).expect("mkdir proj");
        let identity_icon = json!({
            "icon": "folder",
            "iconDataUrl": fake_icon_b64,
            "themeColor": "#3f8fc7",
        })
        .to_string();
        tx.execute(
            "INSERT INTO projects (projectId, name, path, identityIconJson, createdAt, updatedAt) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                pid,
                format!("Project {p:02}"),
                pdir.to_string_lossy().as_ref(),
                identity_icon,
                now
            ],
        )
        .expect("insert project");
        project_ids.push(pid);
    }

    // 6 parked recent projects
    for r in 0..6usize {
        let pid = format!("P-recent-{r:02}");
        let pdir = root.join(format!("recent-{r:02}"));
        std::fs::create_dir_all(&pdir).expect("mkdir recent");
        tx.execute(
            "INSERT INTO projects (projectId, name, path, isRecentProject, recentClosedAt, createdAt, updatedAt) \
             VALUES (?1, ?2, ?3, 1, ?4, ?4, ?4)",
            params![pid, format!("Recent {r:02}"), pdir.to_string_lossy().as_ref(), now],
        )
        .expect("insert recent project");
    }

    // 64 active running stand-in chats across the 12 projects
    for s in 0..64usize {
        let pid = &project_ids[s % project_ids.len()];
        let sid = format!("G-bench-{s:03}");
        let pdir = root.join(format!("proj-{:02}", s % project_ids.len()));
        let runtime = json!({
            "agentSessionId": format!("conv-bench-{s:03}"),
            "firstUserMessage": first_prompt,
            "agentCommand": "claude --dangerously-skip-permissions",
            "agentActivity": {
                "activity": "idle",
                "lastChangedAt": now,
            },
            "nonCliMode": true,
        })
        .to_string();
        let launch = json!({
            "agentLaunchPlan": {
                "command": "claude",
                "args": ["--model", "sonnet", "--verbose"],
                "env": { "RUST_LOG": "info" },
            }
        })
        .to_string();
        tx.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', ?3, 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', ?4, ?5, 'claude', \
             ?6, ?7, ?8, ?8, ?8)",
            params![
                pid,
                sid,
                format!("Stand-in Chat {s:03}"),
                format!("S7k-{pid}-{sid}"),
                pdir.to_string_lossy().as_ref(),
                launch,
                runtime,
                now,
            ],
        )
        .expect("insert active session");
        active_sessions.push((pid.clone(), sid));
    }

    // 10 stopped pinned sessions (exercises presentation selection & sortOrder indexing)
    for s in 0..10usize {
        let pid = &project_ids[s % project_ids.len()];
        let sid = format!("G-stopped-pin-{s:02}");
        let pdir = root.join(format!("proj-{:02}", s % project_ids.len()));
        tx.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, isPinned, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES (?1, ?2, 'agent', ?3, 'stopped', 1, \
             '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}', ?4, ?5, 'claude', \
             '{}', '{}', ?6, ?6, ?6)",
            params![
                pid,
                sid,
                format!("Stopped Pinned {s:02}"),
                format!("S7k-{pid}-{sid}"),
                pdir.to_string_lossy().as_ref(),
                now,
            ],
        )
        .expect("insert stopped pinned session");
    }

    tx.commit().expect("commit fixture");
    (project_ids, active_sessions)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn bench_sessions_list_stream_60_chats() {
    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths);
    std::fs::create_dir_all(state.paths.auth_token_file.parent().expect("auth dir"))
        .expect("mkdir auth");
    std::fs::write(&state.paths.auth_token_file, &state.auth_token).expect("write token");

    let (_project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());
    let db_path = open_gxserver_database(&state.paths)
        .expect("db")
        .path()
        .expect("db path")
        .to_string();
    let (addr, counters) = start_counted_server(state.clone()).await;

    // Connect 2 phone clients with distinct shapes (realistic multi-phone / shape load).
    let mut client_a =
        connect_sessions_list(addr, &state.auth_token, "&iconRefs=1&chosenIconRefs=1").await;
    let mut client_b = connect_sessions_list(
        addr,
        &state.auth_token,
        "&iconRefs=1&chosenIconRefs=1&recentPreview=1",
    )
    .await;

    // Wait for initial eventStreamReady + sessionsListSummary on both clients.
    for client in [&mut client_a, &mut client_b] {
        let mut got_summary = false;
        while let Some(frame) = next_json_frame(client, Duration::from_secs(5)).await {
            if frame["type"] == "sessionsListSummary" {
                assert_eq!(
                    frame["summary"]["sessions"].as_array().map(Vec::len),
                    Some(64)
                );
                got_summary = true;
                break;
            }
        }
        assert!(
            got_summary,
            "client must receive initial sessionsListSummary"
        );
    }

    // Reset counters after initial handshake so Phase 1 measures steady-state unrelated WAL noise.
    let http_reqs_0 = counters.requests.load(Ordering::Acquire);
    let http_bytes_0 = counters.response_bytes.load(Ordering::Acquire);
    let snap_http_0 = counters
        .read_presentation_snapshot_calls
        .load(Ordering::Acquire);
    let snap_builds_0 = full_snapshot_build_count_for_db(&db_path);
    let cpu_0 = process_cpu_us();
    let wall_0 = Instant::now();

    // Phase 1: 6.5s of continuous unrelated WAL writes (every 100ms) + sessionChatAppended broadcasts
    // + 2 explicit readSessionsList pings at t=2.5s and t=5.0s.
    let writer_state = state.clone();
    let (w_pid, w_sid) = active_sessions[0].clone();
    let writer = tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let start = Instant::now();
        let mut i = 1u64;
        while start.elapsed() < Duration::from_millis(6_500) {
            tick.tick().await;
            let state_clone = writer_state.clone();
            let pid = w_pid.clone();
            let sid = w_sid.clone();
            let n = i;
            let _ = tokio::task::spawn_blocking(move || {
                let db = open_gxserver_database(&state_clone.paths).expect("db");
                let _ = db.execute(
                    "INSERT INTO session_chat_resources \
                     (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
                     VALUES (?1, ?2, '[]', '[]', ?3, '2026-12-28T00:00:00.000Z') \
                     ON CONFLICT(projectId, sessionId) DO UPDATE SET entryCount = excluded.entryCount",
                    params![pid, sid, n as i64],
                );
                let _ = db.execute(
                    "INSERT INTO chat_message_numbers \
                     (projectId, sessionId, number, messageId, sentAt, textHash, quote, lineCount, charCount, createdAt) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'hi', 1, 2, '2026-12-28T00:00:00.000Z')",
                    params![pid, sid, n as i64, format!("bench-msg-{n}"), 1000 + n as i64, format!("bh-{n}")],
                );
            })
            .await;
            writer_state.event_hub.broadcast(json!({
                "type": "sessionChatAppended",
                "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                "serverId": writer_state.metadata.server_id,
                "projectId": w_pid,
                "sessionId": w_sid,
                "seq": i,
            }));
            i += 1;
        }
    });

    // Send 2 readSessionsList requests during Phase 1 and drain incoming frames.
    let phase1_start = Instant::now();
    let mut sent_ping_1 = false;
    let mut sent_ping_2 = false;
    let mut phase1_frames = 0u64;
    while phase1_start.elapsed() < Duration::from_millis(6_600) {
        if !sent_ping_1 && phase1_start.elapsed() >= Duration::from_millis(2_500) {
            sent_ping_1 = true;
            client_a
                .send(WsMessage::Text(
                    json!({ "type": "readSessionsList", "requestId": "ping-1" })
                        .to_string()
                        .into(),
                ))
                .await
                .expect("send ping-1");
        }
        if !sent_ping_2 && phase1_start.elapsed() >= Duration::from_millis(5_000) {
            sent_ping_2 = true;
            client_b
                .send(WsMessage::Text(
                    json!({ "type": "readSessionsList", "requestId": "ping-2" })
                        .to_string()
                        .into(),
                ))
                .await
                .expect("send ping-2");
        }
        tokio::select! {
            frame = next_json_frame(&mut client_a, Duration::from_millis(100)) => {
                if frame.is_some() { phase1_frames += 1; }
            }
            frame = next_json_frame(&mut client_b, Duration::from_millis(100)) => {
                if frame.is_some() { phase1_frames += 1; }
            }
        }
    }
    writer.await.expect("writer");

    let wall_1 = wall_0.elapsed();
    let cpu_1 = process_cpu_us().saturating_sub(cpu_0);
    let http_reqs_1 = counters.requests.load(Ordering::Acquire) - http_reqs_0;
    let http_bytes_1 = counters.response_bytes.load(Ordering::Acquire) - http_bytes_0;
    let snap_http_1 = counters
        .read_presentation_snapshot_calls
        .load(Ordering::Acquire)
        - snap_http_0;
    let snap_builds_1 = full_snapshot_build_count_for_db(&db_path) - snap_builds_0;

    // Phase 2: Measure real status transition latencies (working, waiting/approval, question open).
    // Ensure >= MIN_PUSH_GAP_MS quiet window before each transition.
    tokio::time::sleep(Duration::from_millis(2_200)).await;
    while next_json_frame(&mut client_a, Duration::from_millis(50))
        .await
        .is_some()
    {}

    let (t_pid, t_sid) = active_sessions[1].clone();
    let mut latencies_ms = Vec::new();
    let approval_prompt = json!({
        "kind": "approval",
        "tool": "Bash",
        "summary": "cargo test",
    })
    .to_string();
    let transitions: [(&str, Value); 3] = [
        (
            "working",
            json!({
                "agentActivity": {
                    "activity": "working",
                    "workingStartedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    "lastChangedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                },
                "nonCliMode": true,
            }),
        ),
        (
            "waiting_approval",
            json!({
                "agentActivity": {
                    "activity": "attention",
                    "attentionSource": "permissionPrompt",
                    "lastChangedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    "sessionChatPrompt": approval_prompt,
                },
                "nonCliMode": true,
            }),
        ),
        (
            "question_open",
            json!({
                "agentActivity": {
                    "activity": "attention",
                    "attentionSource": "turnComplete",
                    "lastChangedAt": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                },
                "sessionChatOpenQuestions": { "count": 1 },
                "nonCliMode": true,
            }),
        ),
    ];

    for (label, runtime_json) in transitions {
        let started = Instant::now();
        {
            let db = open_gxserver_database(&state.paths).expect("db");
            let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            db.execute(
                "UPDATE sessions SET runtimeSettingsJson = ?3, updatedAt = ?4 \
                 WHERE projectId = ?1 AND sessionId = ?2",
                params![t_pid, t_sid, runtime_json.to_string(), now],
            )
            .expect("update session");
            let repo = DomainRepository::new(&db, &state.metadata.server_id);
            schedule_presentation_session_delta(&state, &db, &repo, &t_pid, &t_sid).expect("delta");
        }
        let mut matched_ms = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let Some(frame) = next_json_frame(&mut client_a, Duration::from_secs(5)).await else {
                break;
            };
            if frame["type"] == "sessionsListPatch" {
                if let Some(upserts) = frame.get("upsert").and_then(Value::as_array) {
                    if let Some(row) = upserts
                        .iter()
                        .find(|r| r["projectId"] == t_pid && r["sessionId"] == t_sid)
                    {
                        let ok = match label {
                            "working" => row["activity"] == "working",
                            "waiting_approval" => {
                                row["activity"] == "attention" && row["awaitingApproval"] == true
                            }
                            "question_open" => {
                                row["pendingQuestionCount"].as_u64().unwrap_or(0) >= 1
                            }
                            _ => false,
                        };
                        if ok {
                            matched_ms = Some(started.elapsed().as_secs_f64() * 1000.0);
                            break;
                        }
                    }
                }
            }
        }
        let ms = matched_ms.unwrap_or_else(|| panic!("transition {label} never arrived"));
        latencies_ms.push((label, ms));
        tokio::time::sleep(Duration::from_millis(2_200)).await;
        while next_json_frame(&mut client_a, Duration::from_millis(50))
            .await
            .is_some()
        {}
    }

    // Phase 3: Microbenchmark HTTP /api/readPresentationSnapshot slim:true (warm cache)
    let only_sessions_json: Vec<Value> = active_sessions
        .iter()
        .map(|(pid, sid)| json!({ "projectId": pid, "sessionId": sid }))
        .collect();
    // Warm the cache once.
    let warm_resp = route_http(
        state.clone(),
        rpc_request(
            "/api/readPresentationSnapshot",
            &state.auth_token,
            json!({ "params": { "slim": true, "iconRefs": true } }),
        ),
        "warm-slim".to_string(),
    )
    .await;
    assert_eq!(warm_resp.response.status(), StatusCode::OK);

    let slim_cpu_0 = process_cpu_us();
    let slim_wall_0 = Instant::now();
    let mut slim_bytes = 0usize;
    for i in 0..200u32 {
        let resp = route_http(
            state.clone(),
            rpc_request(
                "/api/readPresentationSnapshot",
                &state.auth_token,
                json!({ "params": { "slim": true, "iconRefs": true } }),
            ),
            format!("slim-{i}"),
        )
        .await;
        assert_eq!(resp.response.status(), StatusCode::OK);
        slim_bytes += to_bytes(resp.response.into_body(), usize::MAX)
            .await
            .expect("bytes")
            .len();
    }
    let slim_wall_ms = slim_wall_0.elapsed().as_secs_f64() * 1000.0;
    let slim_cpu_ms = process_cpu_us().saturating_sub(slim_cpu_0) as f64 / 1000.0;

    let filt_cpu_0 = process_cpu_us();
    let filt_wall_0 = Instant::now();
    let mut filt_bytes = 0usize;
    for i in 0..200u32 {
        let resp = route_http(
            state.clone(),
            rpc_request(
                "/api/readPresentationSnapshot",
                &state.auth_token,
                json!({
                    "params": {
                        "onlySessions": only_sessions_json,
                        "slim": true,
                        "iconRefs": true,
                        "sessionsOnly": false,
                    }
                }),
            ),
            format!("filt-{i}"),
        )
        .await;
        assert_eq!(resp.response.status(), StatusCode::OK);
        filt_bytes += to_bytes(resp.response.into_body(), usize::MAX)
            .await
            .expect("bytes")
            .len();
    }
    let filt_wall_ms = filt_wall_0.elapsed().as_secs_f64() * 1000.0;
    let filt_cpu_ms = process_cpu_us().saturating_sub(filt_cpu_0) as f64 / 1000.0;

    let secs = wall_1.as_secs_f64();
    eprintln!(
        "\n=== BENCH sessionsList (64 active chats, 12 projects, 2 WS clients, {:.2}s unrelated WAL writes) ===\n\
         Phase 1 (unrelated WAL writes + 2 readSessionsList pings):\n\
           Process CPU:          {:.1} ms ({:.2}% of 1 core)\n\
           Loopback HTTP reqs:   {} ({:.2} req/s)\n\
           Loopback HTTP bytes:  {} B ({:.1} KiB/s)\n\
           HTTP snapshot reqs:   {}\n\
           Full snapshot builds: {}\n\
           WS frames received:   {}\n\
         Phase 2 (real status transition latency on WS):\n\
           {:?}\n\
         Phase 3 (200x HTTP /api/readPresentationSnapshot warm cache):\n\
           slim=true full:       wall={:.1} ms  cpu={:.1} ms  bytes={}\n\
           slim=true filtered:   wall={:.1} ms  cpu={:.1} ms  bytes={}\n",
        secs,
        cpu_1 as f64 / 1000.0,
        (cpu_1 as f64 / (secs * 1_000_000.0)) * 100.0,
        http_reqs_1,
        http_reqs_1 as f64 / secs,
        http_bytes_1,
        (http_bytes_1 as f64 / 1024.0) / secs,
        snap_http_1,
        snap_builds_1,
        phase1_frames,
        latencies_ms,
        slim_wall_ms,
        slim_cpu_ms,
        slim_bytes,
        filt_wall_ms,
        filt_cpu_ms,
        filt_bytes,
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn in_process_summary_matches_legacy_http_across_all_16_shapes() {
    use crate::ghostex_cli::args::parse_args;
    use crate::ghostex_cli::sessions::{
        mobile_summary_value_with_context, swap_chosen_icons_for_refs, swap_icons_for_refs,
    };
    use crate::server::sessions_list_stream::{build_summary_for_test, SummaryShape};

    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths);
    std::fs::create_dir_all(state.paths.auth_token_file.parent().expect("auth dir"))
        .expect("mkdir auth");
    std::fs::write(&state.paths.auth_token_file, &state.auth_token).expect("write token");
    std::fs::create_dir_all(&state.paths.app_config_dir).expect("mkdir config");
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&state.paths),
        json!({
            "sidebarView": "unified",
            "unifiedGroupByProject": true,
            "dimSleepingSessions": true,
            "pinnedSessionOrder": "recent",
            "projectSessionOrder": "alphabetical",
            "sidebarSessionLinks": "inline",
            "sessionLinkOpenTarget": "external",
            "sidebarSpacesEnabled": true,
            "actionsHidden": false,
        })
        .to_string(),
    )
    .expect("write settings");

    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let chosen_icon =
        "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk";
    let space_logo = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAEklEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";
    let p1_dir = temp.path().join("alpha");
    let p2_dir = temp.path().join("beta");
    std::fs::create_dir_all(&p1_dir).expect("mkdir p1");
    std::fs::create_dir_all(&p2_dir).expect("mkdir p2");

    {
        let db = open_gxserver_database(&state.paths).expect("db");
        db.execute(
            "INSERT INTO projects (projectId, name, path, identityIconJson, customCommandsJson, createdAt, updatedAt) \
             VALUES ('P-par-1', 'Alpha', ?1, ?2, ?3, ?4, ?4)",
            params![
                p1_dir.to_string_lossy().as_ref(),
                json!({ "icon": "rocket", "iconDataUrl": chosen_icon, "themeColor": "#3f8fc7" }).to_string(),
                json!([{ "commandId": "cmd-1", "name": "Test", "command": "cargo test", "icon": "terminal" }]).to_string(),
                now
            ],
        )
        .expect("insert P-par-1");
        db.execute(
            "INSERT INTO projects (projectId, name, path, identityIconJson, createdAt, updatedAt) \
             VALUES ('P-par-2', 'Beta', ?1, ?2, ?3, ?3)",
            params![
                p2_dir.to_string_lossy().as_ref(),
                json!({ "icon": "folder", "iconDataUrl": "" }).to_string(),
                now
            ],
        )
        .expect("insert P-par-2");
        // 33 recent projects so recentPreview=true triggers the 30-row preview + moreRecentProjects=true
        for r in 0..33usize {
            let rdir = temp.path().join(format!("rec-{r:02}"));
            std::fs::create_dir_all(&rdir).expect("mkdir rec");
            db.execute(
                "INSERT INTO projects (projectId, name, path, isRecentProject, recentClosedAt, createdAt, updatedAt) \
                 VALUES (?1, ?2, ?3, 1, ?4, ?4, ?4)",
                params![
                    format!("P-rec-{r:02}"),
                    format!("Recent {r:02}"),
                    rdir.to_string_lossy().as_ref(),
                    now
                ],
            )
            .expect("insert recent");
        }
        // Global sidebar command
        db.execute(
            "INSERT INTO global_sidebar_commands (commandId, sortOrder, definitionJson, createdAt, updatedAt) \
             VALUES ('gcmd-1', 1, ?1, ?2, ?2)",
            params![
                json!({ "commandId": "gcmd-1", "name": "Deploy", "actionType": "browser", "url": "https://example.com", "icon": "globe" }).to_string(),
                now
            ],
        )
        .expect("insert global command");
        // Sidebar spaces (with uploaded space logo to verify logo -> logoRef swap), groups, collections, tags, flowLanes
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('sidebarSpaces', ?1, ?2)",
            params![
                json!({
                    "order": ["sp-1"],
                    "spaces": {
                        "sp-1": {
                            "spaceId": "sp-1",
                            "name": "Work",
                            "icon": "rocket",
                            "color": "#3f8fc7",
                            "logo": space_logo,
                            "memberCollectionIds": [],
                            "memberProjectIds": ["P-par-1"]
                        }
                    }
                })
                .to_string(),
                now
            ],
        )
        .expect("insert spaces");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('customSessionTags', ?1, ?2)",
            params![
                json!({
                    "order": ["tag-custom-1"],
                    "tags": {
                        "tag-custom-1": { "tagId": "tag-custom-1", "name": "Urgent", "icon": "flame", "color": "#ff5555" }
                    }
                })
                .to_string(),
                now
            ],
        )
        .expect("insert tags");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES ('workspaceGroups', ?1, ?2)",
            params![
                json!({
                    "projectOrder": ["P-par-2", "P-par-1"],
                    "projects": {
                        "P-par-1": { "groups": [{ "groupId": "grp-1", "title": "Core", "sessionIds": ["G-par-1"] }] }
                    }
                })
                .to_string(),
                now
            ],
        )
        .expect("insert groups");
        // Active running session + active sleeping session + stopped pinned session (for sortOrder parity)
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, isPinned, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES ('P-par-1', 'G-par-1', 'agent', 'Chat One', 'running', 1, \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', 'S7k-P-par-1-G-par-1', ?1, 'claude', \
             '{}', ?2, ?3, ?3, ?3)",
            params![
                p1_dir.to_string_lossy().as_ref(),
                json!({
                    "agentSessionId": "conv-par-1",
                    "agentActivity": { "activity": "idle", "lastChangedAt": now },
                    "sessionChatOpenQuestions": { "count": 2 },
                    "nonCliMode": true,
                })
                .to_string(),
                now
            ],
        )
        .expect("insert G-par-1");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, isPinned, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES ('P-par-1', 'G-par-stopped', 'agent', 'Stopped Pin', 'stopped', 1, \
             '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}', 'S7k-P-par-1-G-par-stopped', ?1, 'claude', \
             '{}', '{}', ?2, ?2, ?2)",
            params![p1_dir.to_string_lossy().as_ref(), now],
        )
        .expect("insert G-par-stopped");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES ('P-par-2', 'G-par-2', 'agent', 'Chat Two', 'running', \
             '{\"lifecycleState\":\"exists\",\"provider\":\"zmx\"}', 'S7k-P-par-2-G-par-2', ?1, 'claude', \
             '{}', ?2, ?3, ?3, ?3)",
            params![
                p2_dir.to_string_lossy().as_ref(),
                json!({
                    "agentSessionId": "conv-par-2",
                    "agentActivity": { "activity": "idle", "lastChangedAt": now },
                    "nonCliMode": true,
                })
                .to_string(),
                now
            ],
        )
        .expect("insert G-par-2");
        // Queued prompt, draft, note
        db.execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt) \
             VALUES ('q1', 'P-par-1', 'G-par-1', 1, 'follow up', 'queued', ?1, ?1)",
            params![now],
        )
        .expect("insert queue");
        db.execute(
            "INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt) \
             VALUES ('P-par-1', 'G-par-1', 'draft text', 'test-client', ?1)",
            params![now],
        )
        .expect("insert draft");
        db.execute(
            "INSERT INTO session_agent_notes (agentSessionId, note, createdAt, updatedAt) \
             VALUES ('conv-par-1', 'important note', ?1, ?1)",
            params![now],
        )
        .expect("insert note");
    }

    // Seed cached gitStatus (with branch + additions/deletions so keep_read_git_fields is tested)
    crate::session_git_status::set_cached_session_git_status_for_test(
        &p1_dir.to_string_lossy(),
        Some(crate::session_git_status::SessionGitStatus {
            branch: Some("feat/parity".to_string()),
            additions: 42,
            deletions: 7,
            pull_request: None,
            updated_at: now.clone(),
        }),
    );

    let open_pane = "S1:P-par-1:G-par-1";
    state
        .client_presence
        .update_open_panes("desktop", [open_pane.to_string()].into());

    let (addr, counters) = start_counted_server(state.clone()).await;
    let server_url = format!("http://{addr}");
    let auth_token = state.auth_token.clone();
    let test_settings = crate::shared_settings_file::read_shared_settings_arc(&state.paths)
        .and_then(|value| value.as_object().cloned())
        .unwrap_or_default();
    let client_storage = state.paths.app_state_dir.join("client-storage.sqlite3");

    for bits in 0u8..16 {
        let shape = SummaryShape {
            recent_preview: (bits & 1) != 0,
            icon_refs: (bits & 2) != 0,
            flow_lanes: (bits & 4) != 0,
            chosen_icon_refs: (bits & 8) != 0,
        };

        // 1. Legacy HTTP path (exact origin/main sessions_list_stream::build) via explicit
        // `--server` / `--token` flags and settings/client_storage context (zero env mutation).
        let legacy_shape = shape;
        let legacy_server_url = server_url.clone();
        let legacy_token = auth_token.clone();
        let legacy_settings = test_settings.clone();
        let legacy_client_storage = client_storage.clone();
        let mut legacy = tokio::task::spawn_blocking(move || {
            let mut flags = parse_args(&[]).flags;
            flags.insert_text("server", &legacy_server_url);
            flags.insert_text("token", &legacy_token);
            if legacy_shape.icon_refs {
                flags.insert_bool("iconRefs", true);
            }
            if legacy_shape.chosen_icon_refs {
                flags.insert_bool("chosenIconRefs", true);
            }
            flags.insert_bool("recentPreview", legacy_shape.recent_preview);
            flags.insert_bool("flowLanes", legacy_shape.flow_lanes);
            let Value::Object(mut map) = mobile_summary_value_with_context(
                &flags,
                false,
                legacy_settings,
                &legacy_client_storage,
            )
            .expect("legacy") else {
                panic!("legacy summary must be object");
            };
            if let Some(Value::Array(sessions)) = map.get_mut("sessions") {
                for session in sessions {
                    if let Some(Value::Object(git)) = session.get_mut("gitStatus") {
                        git.retain(|key, _| key == "branch");
                    }
                }
            }
            if legacy_shape.icon_refs {
                swap_icons_for_refs(&mut map);
            }
            if legacy_shape.chosen_icon_refs {
                swap_chosen_icons_for_refs(&mut map);
            }
            map
        })
        .await
        .expect("legacy task");

        // 2. New in-process path — assert ZERO loopback HTTP calls during it!
        let http_before = counters.requests.load(Ordering::Acquire);
        let mut in_proc = build_summary_for_test(state.clone(), shape)
            .await
            .expect("in-process build");
        let http_after = counters.requests.load(Ordering::Acquire);
        assert_eq!(
            http_after, http_before,
            "in-process build for {shape:?} must make 0 loopback HTTP requests"
        );

        assert_eq!(in_proc["openPanes"], json!([open_pane]));

        // Both must carry a non-empty string revision; strip the fresh UUID before deep comparison.
        assert!(legacy
            .remove("revision")
            .and_then(|v| v.as_str().map(|s| !s.is_empty()))
            .unwrap_or(false));
        assert!(in_proc
            .remove("revision")
            .and_then(|v| v.as_str().map(|s| !s.is_empty()))
            .unwrap_or(false));

        assert_eq!(
            serde_json::to_string(&Value::Object(in_proc)).expect("json"),
            serde_json::to_string(&Value::Object(legacy)).expect("json"),
            "byte/JSON parity mismatch for shape {shape:?}"
        );
    }

    // Clean up static test git status cache entry.
    crate::session_git_status::set_cached_session_git_status_for_test(
        &p1_dir.to_string_lossy(),
        None,
    );
}

#[tokio::test]
async fn slim_and_filtered_http_snapshot_views_are_byte_identical_to_cloned_mutations() {
    use crate::server::route_http::slim_payloads::{
        slim_presentation_snapshot, FilteredSnapshotView, SlimSnapshotView,
    };

    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (_project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());

    // Warm the repair gate and cached full snapshot via /api/readPresentationSnapshot so every
    // subsequent read hits the exact same `Arc<Value>` (identical `generatedAt`).
    let warm = route_http(
        state.clone(),
        rpc_request(
            "/api/readPresentationSnapshot",
            &state.auth_token,
            json!({ "params": { "slim": false, "iconRefs": false } }),
        ),
        "warm-parity".to_string(),
    )
    .await;
    assert_eq!(warm.response.status(), StatusCode::OK);
    let db = open_gxserver_database(&state.paths).expect("db");
    let cached = read_cached_full_presentation_snapshot_in_sequence(
        &state,
        &db,
        state.metadata.server_id.as_str(),
    )
    .expect("cached");
    drop(db);

    for icon_refs in [false, true] {
        let base = if icon_refs {
            cached.http_icon_refs_snapshot()
        } else {
            cached.snapshot(false)
        };

        // 1. Full slim=true parity (SlimSnapshotView vs clone + slim_presentation_snapshot).
        // Note: `serde_json` uses `IndexMap` (`preserve_order`) where `remove("groups")` uses
        // `swap_remove`, shifting the last key into `groups`'s old slot; `SlimSnapshotView` skips
        // `groups` in-place while producing the exact same JSON object value.
        let mut expected = json!({ "snapshot": (*base).clone() });
        slim_presentation_snapshot(&mut expected, true, false);
        let actual_str =
            serde_json::to_string(&json!({ "snapshot": SlimSnapshotView::new(base.clone()) }))
                .expect("actual");
        let actual_val: Value = serde_json::from_str(&actual_str).expect("parse actual");
        assert_eq!(
            actual_val, expected,
            "SlimSnapshotView JSON mismatch for icon_refs={icon_refs}"
        );

        // 2. Filtered onlySessions parity for both slim=true and slim=false
        let subset: Vec<(String, String)> = active_sessions.iter().take(15).cloned().collect();
        for slim in [false, true] {
            let view = FilteredSnapshotView::try_new(base.clone(), &subset, slim)
                .expect("all subset keys exist");
            let actual_str = serde_json::to_string(&json!({ "snapshot": view })).expect("actual");
            let actual_val: Value = serde_json::from_str(&actual_str).expect("parse actual");

            // Reference implementation (clone + filter + optional slim)
            let wanted: std::collections::HashSet<(&str, &str)> = subset
                .iter()
                .map(|(p, s)| (p.as_str(), s.as_str()))
                .collect();
            let mut ref_root = base.as_object().expect("obj").clone();
            let mut kept_by_project: std::collections::HashMap<
                String,
                std::collections::HashSet<String>,
            > = std::collections::HashMap::new();
            if let Some(Value::Array(sessions)) = ref_root.get_mut("sessions") {
                sessions.retain(|s| {
                    let keep = s
                        .get("projectId")
                        .and_then(Value::as_str)
                        .zip(s.get("sessionId").and_then(Value::as_str))
                        .is_some_and(|pair| wanted.contains(&pair));
                    if keep && !slim {
                        kept_by_project
                            .entry(s["projectId"].as_str().unwrap().to_string())
                            .or_default()
                            .insert(s["sessionId"].as_str().unwrap().to_string());
                    }
                    keep
                });
            }
            if slim {
                ref_root.remove("groups");
            } else if let Some(Value::Array(groups)) = ref_root.get_mut("groups") {
                for group in groups {
                    let pid = group["projectId"].as_str().unwrap_or_default().to_string();
                    let kept = kept_by_project.get(&pid);
                    if let Some(Value::Array(ids)) = group.get_mut("sessionIds") {
                        ids.retain(|id| {
                            id.as_str()
                                .is_some_and(|id| kept.is_some_and(|set| set.contains(id)))
                        });
                    }
                }
            }
            let mut expected_filt = json!({ "snapshot": Value::Object(ref_root) });
            if slim {
                slim_presentation_snapshot(&mut expected_filt, true, false);
            }
            assert_eq!(
                actual_val, expected_filt,
                "FilteredSnapshotView JSON mismatch for icon_refs={icon_refs}, slim={slim}"
            );
        }

        // 3. Missing session key returns None so caller falls back to keyed SQLite read.
        let missing = vec![("P-does-not-exist".to_string(), "G-missing".to_string())];
        assert!(FilteredSnapshotView::try_new(base.clone(), &missing, true).is_none());

        // 4. End-to-end HTTP `/api/readPresentationSnapshot` route returns exact same JSON.
        let http_full_slim = route_http(
            state.clone(),
            rpc_request(
                "/api/readPresentationSnapshot",
                &state.auth_token,
                json!({ "params": { "slim": true, "iconRefs": icon_refs } }),
            ),
            format!("e2e-full-{icon_refs}"),
        )
        .await;
        assert_eq!(http_full_slim.response.status(), StatusCode::OK);
        let http_full_body: Value = serde_json::from_slice(
            &to_bytes(http_full_slim.response.into_body(), usize::MAX)
                .await
                .expect("body"),
        )
        .expect("json");
        let mut http_full_snap = http_full_body["result"]["snapshot"].clone();
        let mut expected_full_snap = expected["snapshot"].clone();
        if let Some(obj) = http_full_snap.as_object_mut() {
            obj.remove("generatedAt");
        }
        if let Some(obj) = expected_full_snap.as_object_mut() {
            obj.remove("generatedAt");
        }
        assert_eq!(
            http_full_snap, expected_full_snap,
            "HTTP slim=true full snapshot mismatch for icon_refs={icon_refs}"
        );

        let subset_params: Vec<Value> = active_sessions
            .iter()
            .take(15)
            .map(|(p, s)| json!({ "projectId": p, "sessionId": s }))
            .collect();
        let http_filt_slim = route_http(
            state.clone(),
            rpc_request(
                "/api/readPresentationSnapshot",
                &state.auth_token,
                json!({
                    "params": {
                        "onlySessions": subset_params,
                        "slim": true,
                        "iconRefs": icon_refs,
                        "sessionsOnly": false,
                    }
                }),
            ),
            format!("e2e-filt-{icon_refs}"),
        )
        .await;
        assert_eq!(http_filt_slim.response.status(), StatusCode::OK);
        let http_filt_body: Value = serde_json::from_slice(
            &to_bytes(http_filt_slim.response.into_body(), usize::MAX)
                .await
                .expect("body"),
        )
        .expect("json");
        let filt_view = FilteredSnapshotView::try_new(
            base.clone(),
            &active_sessions.iter().take(15).cloned().collect::<Vec<_>>(),
            true,
        )
        .expect("view");
        let mut http_filt_snap = http_filt_body["result"]["snapshot"].clone();
        let mut expected_filt_snap: Value =
            serde_json::from_str(&serde_json::to_string(&filt_view).expect("view json"))
                .expect("parse view");
        if let Some(obj) = http_filt_snap.as_object_mut() {
            obj.remove("generatedAt");
        }
        if let Some(obj) = expected_filt_snap.as_object_mut() {
            obj.remove("generatedAt");
        }
        assert_eq!(
            http_filt_snap, expected_filt_snap,
            "HTTP slim=true filtered snapshot mismatch for icon_refs={icon_refs}"
        );
    }
}

/// Asks for the list and waits for the answer to that very question, past any other frame
/// (`cloudBoxesList`, a patch another test's overlay caused).
async fn read_sessions_list(client: &mut WsClient, request_id: &str) -> Value {
    client
        .send(WsMessage::Text(
            json!({ "type": "readSessionsList", "requestId": request_id })
                .to_string()
                .into(),
        ))
        .await
        .expect("send readSessionsList");
    let deadline = Instant::now() + Duration::from_secs(30);
    while let Some(frame) =
        next_json_frame(client, deadline.saturating_duration_since(Instant::now())).await
    {
        if frame["requestId"] == request_id {
            return frame;
        }
    }
    panic!("no answer to readSessionsList {request_id}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unrelated_wal_writes_and_chat_frames_do_not_trigger_rebuilds_or_loopback_http() {
    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (_project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());
    let db_path = open_gxserver_database(&state.paths)
        .expect("db")
        .path()
        .expect("db path")
        .to_string();
    let (addr, counters) = start_counted_server(state.clone()).await;

    let mut client =
        connect_sessions_list(addr, &state.auth_token, "&iconRefs=1&chosenIconRefs=1").await;

    let mut got_summary = false;
    while let Some(frame) = next_json_frame(&mut client, Duration::from_secs(5)).await {
        if frame["type"] == "sessionsListSummary" {
            assert_eq!(
                frame["summary"]["sessions"].as_array().map(Vec::len),
                Some(64)
            );
            got_summary = true;
            break;
        }
    }
    assert!(got_summary, "must receive initial sessionsListSummary");
    assert_eq!(
        counters.requests.load(Ordering::Acquire),
        0,
        "initial sessionsListSummary must use 0 loopback HTTP requests"
    );

    // Other tests change the overlays too. The answer to a read asked after `overlays_before` holds
    // every change up to it, so nothing from before the quiet stretch is rebuilt during it.
    let overlays_before = crate::presentation::PresentationSnapshotOverlays::read();
    read_sessions_list(&mut client, "req-settled").await;
    let builds_before = full_snapshot_build_count_for_db(&db_path);
    let track = crate::presentation::presentation_db_write_track(&db_path);
    let pres_gen_before = track.presentation_write_gen();
    let global_cmd_gen_before = track.global_sidebar_commands_write_gen();
    let event_changes_before = state.event_hub.presentation_change_count();
    let (pid, sid) = active_sessions[0].clone();
    let (_, sid2) = active_sessions[1].clone();
    // Another database's revisions are not this list's either (the tests beside this one write theirs).
    let other_temp = tempfile::tempdir().expect("tempdir");
    let other = test_app_state(get_gxserver_paths(Some(other_temp.path().to_path_buf())));

    // Write unrelated tables + WAL checkpoint + sessionChatAppended broadcasts for 5.5s
    // (exceeding both MIN_PUSH_GAP_MS=2s and REBUILD_MS=5s on idle chats!).
    let start = Instant::now();
    let mut seq = 1u64;
    while start.elapsed() < Duration::from_millis(5_500) {
        {
            let db = open_gxserver_database(&state.paths).expect("db");
            db.execute(
                "INSERT INTO session_chat_resources \
                 (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
                 VALUES (?1, ?2, '[]', '[]', ?3, '2026-12-28T00:00:00.000Z') \
                 ON CONFLICT(projectId, sessionId) DO UPDATE SET entryCount = excluded.entryCount",
                params![pid, sid, seq as i64],
            )
            .expect("write resources");
            db.execute(
                "INSERT INTO chat_message_numbers \
                 (projectId, sessionId, number, messageId, sentAt, textHash, quote, lineCount, charCount, createdAt) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'hi', 1, 2, '2026-12-28T00:00:00.000Z')",
                params![pid, sid, seq as i64, format!("unrelated-{seq}"), 1000 + seq as i64, format!("hash-{seq}")],
            )
            .expect("write msg num");
            db.execute(
                "INSERT INTO agent_message_deliveries \
                 (senderProjectId, senderSessionId, sendRequestId, projectId, sessionId, needles, sentAtMs, state, updatedAtMs) \
                 VALUES (?1, ?2, ?3, ?1, ?4, '[]', 1000, 'delivered', 1001)",
                params![pid, sid, format!("deliv-{seq}"), sid2],
            )
            .expect("write delivery");
            db.execute(
                "INSERT INTO session_handovers \
                 (handoverId, fromProjectId, fromSessionId, toProjectId, toSessionId, fromAgent, toAgent, mode, createdAt) \
                 VALUES (?1, ?2, ?3, ?2, ?4, 'claude', 'claude', 'new_session', '2026-12-28T00:00:00.000Z')",
                params![format!("ho-{seq}"), pid, sid, sid2],
            )
            .expect("write handover");
            let _ = db.execute_batch("PRAGMA wal_checkpoint(PASSIVE);");
        }
        crate::presentation::increment_presentation_revision(
            &open_gxserver_database(&other.paths).expect("other db"),
        )
        .expect("other revision");
        state.event_hub.broadcast(json!({
            "type": "sessionChatAppended",
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "serverId": state.metadata.server_id,
            "projectId": pid,
            "sessionId": sid,
            "seq": seq,
        }));
        if seq == 5 {
            let reply = read_sessions_list(&mut client, "req-quiet").await;
            if crate::presentation::PresentationSnapshotOverlays::read() == overlays_before {
                assert_eq!(reply["type"], "sessionsListAlive");
            } else {
                assert!(
                    reply["type"] == "sessionsListAlive" || reply["type"] == "sessionsListPatch",
                    "unexpected reply type: {reply}"
                );
            }
        }
        seq += 1;
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    assert_eq!(
        track.presentation_write_gen(),
        pres_gen_before,
        "unrelated tables must not bump 15-table presentation_write_gen"
    );
    assert_eq!(
        track.global_sidebar_commands_write_gen(),
        global_cmd_gen_before,
        "unrelated tables must not bump global_sidebar_commands_write_gen"
    );
    assert_eq!(
        state.event_hub.presentation_change_count(),
        event_changes_before,
        "sessionChatAppended frames must not bump presentation_change_count"
    );
    assert_eq!(
        counters.requests.load(Ordering::Acquire),
        0,
        "sessionsList stream must make 0 loopback HTTP requests"
    );
    assert_eq!(
        counters.response_bytes.load(Ordering::Acquire),
        0,
        "sessionsList stream must transfer 0 loopback HTTP bytes"
    );
    if crate::presentation::PresentationSnapshotOverlays::read() == overlays_before {
        assert_eq!(
            full_snapshot_build_count_for_db(&db_path) - builds_before,
            0,
            "unrelated WAL writes and chat frames must trigger 0 full snapshot rebuilds"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn real_changes_emit_immediately_on_sessions_list_stream() {
    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    std::fs::create_dir_all(&state.paths.app_config_dir).expect("mkdir config");
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&state.paths),
        json!({ "actionsHidden": false }).to_string(),
    )
    .expect("write initial settings");
    let (project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());
    let (addr, counters) = start_counted_server(state.clone()).await;

    let mut client =
        connect_sessions_list(addr, &state.auth_token, "&iconRefs=1&chosenIconRefs=1").await;

    let mut got_summary = false;
    while let Some(frame) = next_json_frame(&mut client, Duration::from_secs(5)).await {
        if frame["type"] == "sessionsListSummary" {
            got_summary = true;
            break;
        }
    }
    assert!(got_summary, "must receive initial summary");

    let (pid, sid) = active_sessions[0].clone();
    let p0 = project_ids[0].clone();
    let mut pres_rx = state.event_hub.subscribe_presentation_changes();

    // Helper: drain any buffered/trailing frames and wait until a clean `MIN_PUSH_GAP_MS` quiet
    // window has elapsed after the last received summary/patch so parallel test load or sibling
    // overlay frames never leave `pushed_at` hot at the start of a step.
    async fn wait_quiet_push_gap(client: &mut WsClient) {
        let gap = Duration::from_millis(2_200);
        let mut last_push = Instant::now();
        let hard_cap = Instant::now() + Duration::from_secs(6);
        while last_push.elapsed() < gap && Instant::now() < hard_cap {
            let rem = gap.saturating_sub(last_push.elapsed());
            if let Some(frame) = next_json_frame(client, rem).await {
                if frame["type"] == "sessionsListPatch" || frame["type"] == "sessionsListSummary" {
                    last_push = Instant::now();
                }
            }
        }
    }

    // Helper: wait for an unrequested server-pushed patch matching `pred` using CI-safe deadlines.
    async fn wait_for_patch(
        step: &str,
        client: &mut WsClient,
        max_wait: Duration,
        mut pred: impl FnMut(&Value) -> bool,
    ) -> Value {
        let deadline = Instant::now() + max_wait;
        while Instant::now() < deadline {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let Some(frame) = next_json_frame(client, remaining).await else {
                break;
            };
            if frame["type"] == "sessionsListPatch" && pred(&frame) {
                return frame;
            }
        }
        panic!("step {step}: timed out after {max_wait:?} waiting for matching sessionsListPatch");
    }

    // Deterministic check: high-frequency `sessionChatAppended` frames must NOT wake `pres_rx`.
    pres_rx.borrow_and_update();
    state.event_hub.broadcast(json!({
        "type": "sessionChatAppended",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id,
        "projectId": pid,
        "sessionId": sid,
        "seq": 1,
    }));
    assert!(
        !pres_rx.has_changed().unwrap_or(true),
        "sessionChatAppended must not wake presentation_changes watch"
    );

    wait_quiet_push_gap(&mut client).await;

    // 1. Real status transition: idle -> working (wakes presentation_changes watch immediately!)
    pres_rx.borrow_and_update();
    let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = ?3, updatedAt = ?4 WHERE projectId = ?1 AND sessionId = ?2",
            params![
                pid,
                sid,
                json!({
                    "agentActivity": {
                        "activity": "working",
                        "workingStartedAt": now,
                        "lastChangedAt": now,
                    },
                    "nonCliMode": true,
                })
                .to_string(),
                now
            ],
        )
        .expect("update working");
        let repo = DomainRepository::new(&db, &state.metadata.server_id);
        schedule_presentation_session_delta(&state, &db, &repo, &pid, &sid).expect("delta");
    }
    assert!(
        pres_rx.has_changed().unwrap_or(false),
        "working transition must wake presentation_changes watch immediately"
    );
    wait_for_patch("working", &mut client, Duration::from_secs(5), |frame| {
        frame["upsert"].as_array().into_iter().flatten().any(|row| {
            row["projectId"] == pid && row["sessionId"] == sid && row["activity"] == "working"
        })
    })
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 2. Real question open + approval card transition
    pres_rx.borrow_and_update();
    let approval_prompt = json!({
        "kind": "approval",
        "tool": "Bash",
        "summary": "git status",
    })
    .to_string();
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = ?3, updatedAt = ?4 WHERE projectId = ?1 AND sessionId = ?2",
            params![
                pid,
                sid,
                json!({
                    "agentActivity": {
                        "activity": "attention",
                        "attentionSource": "permissionPrompt",
                        "lastChangedAt": now,
                        "sessionChatPrompt": approval_prompt,
                    },
                    "sessionChatOpenQuestions": { "count": 1 },
                    "nonCliMode": true,
                })
                .to_string(),
                now
            ],
        )
        .expect("update approval+question");
        let repo = DomainRepository::new(&db, &state.metadata.server_id);
        schedule_presentation_session_delta(&state, &db, &repo, &pid, &sid).expect("delta");
    }
    assert!(
        pres_rx.has_changed().unwrap_or(false),
        "approval+question transition must wake presentation_changes watch immediately"
    );
    wait_for_patch(
        "approval+question",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["upsert"].as_array().into_iter().flatten().any(|row| {
                row["projectId"] == pid
                    && row["sessionId"] == sid
                    && row["awaitingApproval"] == true
                    && row["pendingQuestionCount"] == 1
            })
        },
    )
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 2b. Snoozing the wait clears awaitingApproval immediately via session_snoozed_waits::set
    pres_rx.borrow_and_update();
    let until_ms = chrono::Utc::now().timestamp_millis() + 60_000;
    crate::session_snoozed_waits::set(
        &state,
        &pid,
        &sid,
        &crate::session_snoozed_waits::Which::All,
        Some(until_ms),
    )
    .expect("snooze wait");
    assert!(
        pres_rx.has_changed().unwrap_or(false),
        "waitSnoozed transition must wake presentation_changes watch immediately"
    );
    wait_for_patch(
        "waitSnoozed",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["upsert"].as_array().into_iter().flatten().any(|row| {
                row["projectId"] == pid
                    && row["sessionId"] == sid
                    && row.get("awaitingApproval").and_then(Value::as_bool) != Some(true)
            })
        },
    )
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 2c. Coordinator remote thread addition emits immediately (non-broadcasting DB write caught
    // on next 1s tick via 15-table `coordinator_remote_threads` write gen).
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        db.execute(
            "INSERT OR IGNORE INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 'Speed', '', '[]', ?3, ?3)",
            params![pid, sid, now],
        )
        .expect("insert coordinator");
        db.execute(
            "INSERT INTO coordinator_remote_threads \
             (serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, createdAt, updatedAt) \
             VALUES ('S-remote-1', 'P-rem-1', 'G-rem-1', ?1, ?2, 'bench', 'Remote Thread 1', ?3, ?3)",
            params![pid, sid, now],
        )
        .expect("insert remote thread");
    }
    wait_for_patch(
        "coordinator_remote_threads",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["upsert"].as_array().into_iter().flatten().any(|row| {
                row["projectId"] == pid
                    && row["sessionId"] == sid
                    && row["coordinatorRemoteThreads"]
                        .as_array()
                        .is_some_and(|threads| {
                            threads.iter().any(|t| {
                                t["serverId"] == "S-remote-1" && t["sessionId"] == "G-rem-1"
                            })
                        })
            })
        },
    )
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 3. Project rename edit (wakes presentation_changes watch immediately)
    pres_rx.borrow_and_update();
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        db.execute(
            "UPDATE projects SET name = 'Renamed Alpha', updatedAt = ?2 WHERE projectId = ?1",
            params![p0, now],
        )
        .expect("rename project");
        let repo = DomainRepository::new(&db, &state.metadata.server_id);
        schedule_presentation_project_delta(&state, &db, &repo, &p0, "projectUpdated")
            .expect("project delta");
    }
    assert!(
        pres_rx.has_changed().unwrap_or(false),
        "project rename must wake presentation_changes watch immediately"
    );
    wait_for_patch(
        "project_rename",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["set"]["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|p| p["projectId"] == p0 && p["name"] == "Renamed Alpha")
        },
    )
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 4. Non-broadcasting overlay change (`secret_requests`) -> invalidates on next 1s check tick!
    let (pid2, sid2) = active_sessions[2].clone();
    let created = crate::secret_requests::create(crate::secret_requests::NewSecretRequest {
        project_id: pid2.clone(),
        session_id: sid2.clone(),
        label: "API_TOKEN".to_string(),
        reason: "stream overlay test".to_string(),
        forwarded_to: None,
        placeholder: None,
        accepts_reference: false,
        timeout: Duration::from_secs(60),
        ask_again: true,
    })
    .expect("create secret request");
    let _secret_guard = SecretCancelGuard(created.id.clone());
    wait_for_patch(
        "secret_requests",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["upsert"].as_array().into_iter().flatten().any(|row| {
                row["projectId"] == pid2
                    && row["sessionId"] == sid2
                    && row["awaitingApproval"] == true
            })
        },
    )
    .await;
    drop(_secret_guard);

    wait_quiet_push_gap(&mut client).await;

    // 5. Non-broadcasting `global_sidebar_commands` write -> invalidates on next 1s check tick!
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        db.execute(
            "INSERT INTO global_sidebar_commands (commandId, sortOrder, definitionJson, createdAt, updatedAt) \
             VALUES ('gcmd-stream', 1, ?1, ?2, ?2)",
            params![
                json!({ "commandId": "gcmd-stream", "name": "Build", "command": "cargo build", "icon": "terminal" }).to_string(),
                now
            ],
        )
        .expect("insert global command");
    }
    wait_for_patch(
        "global_sidebar_commands",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["set"]["globalQuickActions"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|a| a["commandId"] == "gcmd-stream")
        },
    )
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 6. Shared settings file edit (`sidebarView: "unified"`) without broadcast -> detected on next 1s check!
    std::fs::create_dir_all(&state.paths.app_config_dir).expect("mkdir config");
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&state.paths),
        json!({ "actionsHidden": false, "sidebarView": "unified" }).to_string(),
    )
    .expect("write settings");
    wait_for_patch(
        "shared_settings_file",
        &mut client,
        Duration::from_secs(5),
        |frame| frame["set"]["sidebarView"] == "unified",
    )
    .await;

    wait_quiet_push_gap(&mut client).await;

    // 7. External/unpooled SQLite write (`Connection::open`) while pool is idle -> detected on next 1s check!
    {
        let external = rusqlite::Connection::open(&state.paths.state_db_file).expect("unpooled");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        external
            .execute(
                "INSERT INTO session_chat_queued_prompts \
                 (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt) \
                 VALUES ('qp-ext', ?1, ?2, 1, 'external queue', 'queued', ?3, ?3)",
                params![pid2, sid2, now],
            )
            .expect("external insert");
    }
    wait_for_patch(
        "external_sqlite_write",
        &mut client,
        Duration::from_secs(5),
        |frame| {
            frame["upsert"].as_array().into_iter().flatten().any(|row| {
                row["projectId"] == pid2
                    && row["sessionId"] == sid2
                    && row["queuedPromptCount"] == 1
            })
        },
    )
    .await;

    assert_eq!(
        counters.requests.load(Ordering::Acquire),
        0,
        "entire sessionsList stream lifecycle must make 0 loopback HTTP requests"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stream_handles_hud_error_cursor_config_and_bounded_external_reanchor() {
    use crate::server::sessions_list_stream::{
        build_summary_for_test, expire_slot_origin_for_test, keyed_fallbacks_for_test,
        set_cursor_config_path_for_test, shared_summary_for_test, slot_is_cached_for_test,
        stream_stamp_matches_for_test, SummaryShape,
    };

    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    std::fs::create_dir_all(&state.paths.app_config_dir).expect("mkdir config");
    std::fs::write(
        crate::shared_settings_file::shared_settings_path(&state.paths),
        json!({ "actionsHidden": false }).to_string(),
    )
    .expect("write settings");
    let (_project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());
    let db_path = open_gxserver_database(&state.paths)
        .expect("db")
        .path()
        .expect("db path")
        .to_string();
    let shape = SummaryShape {
        icon_refs: true,
        chosen_icon_refs: true,
        recent_preview: false,
        flow_lanes: false,
    };

    // 1. Cursor `cli-config.json` edits invalidate `StreamStamp` immediately (injected path,
    // zero process-env mutation).
    let cursor_dir = temp.path().join("cursor-cfg");
    std::fs::create_dir_all(&cursor_dir).expect("mkdir cursor");
    let cursor_cfg = cursor_dir.join("cli-config.json");
    set_cursor_config_path_for_test(&state, Some(cursor_cfg.clone()));
    let (_, before_cursor_stamp) = stream_stamp_matches_for_test(&state, &db_path, shape, "");
    std::fs::write(
        &cursor_cfg,
        json!({ "model": { "modelId": "gpt-5.4" } }).to_string(),
    )
    .expect("write cursor config");
    let (same_after_cursor, _) =
        stream_stamp_matches_for_test(&state, &db_path, shape, &before_cursor_stamp);
    assert!(
        !same_after_cursor,
        "editing Cursor cli-config.json must invalidate StreamStamp immediately"
    );

    // A chat opened as a pane on the computer reaches the phone with the next check.
    let (_, before_pane) = stream_stamp_matches_for_test(&state, &db_path, shape, "");
    state
        .client_presence
        .update_open_panes("desktop", ["S1:P1:G1".to_string()].into());
    let (same_after_pane, _) = stream_stamp_matches_for_test(&state, &db_path, shape, &before_pane);
    assert!(!same_after_pane);

    // 2. Bounded external-write re-anchor: after an unrelated pooled write advances
    // `any_pooled_write_gen`, a subsequent unhooked external SQLite write is still picked up once
    // `MAX_IDLE_REUSE_MS` elapses (and the 5s presentation snapshot cache TTL expires).
    let initial = shared_summary_for_test(&state, shape)
        .await
        .expect("initial shared summary");
    assert!(
        slot_is_cached_for_test(&state, shape).await,
        "healthy build should populate the shared slot cache"
    );
    let (pid, sid) = active_sessions[0].clone();
    let initial_queued = initial["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["projectId"] == pid && row["sessionId"] == sid)
        .and_then(|row| row.get("queuedPromptCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert_eq!(initial_queued, 0);

    // Unrelated pooled write moves `any_pooled_write_gen` without moving `StreamStamp`.
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        db.execute(
            "INSERT INTO session_chat_resources \
             (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
             VALUES (?1, ?2, '[]', '[]', 1, '2026-12-28T00:00:00.000Z') \
             ON CONFLICT(projectId, sessionId) DO UPDATE SET entryCount = excluded.entryCount",
            params![pid, sid],
        )
        .expect("unrelated pooled write");
    }
    // Unhooked external SQLite connection commits a queued prompt.
    {
        let external = rusqlite::Connection::open(&state.paths.state_db_file).expect("unpooled");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        external
            .execute(
                "INSERT INTO session_chat_queued_prompts \
                 (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt) \
                 VALUES ('qp-after-pooled', ?1, ?2, 1, 'external after pooled', 'queued', ?3, ?3)",
                params![pid, sid, now],
            )
            .expect("external queued prompt");
    }
    // Wait past the 5s `CachedPresentationSnapshot` TTL and expire the slot's idle reuse bound.
    tokio::time::sleep(Duration::from_millis(5_200)).await;
    expire_slot_origin_for_test(&state, shape).await;
    let refreshed = shared_summary_for_test(&state, shape)
        .await
        .expect("re-anchored summary");
    let refreshed_queued = refreshed["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .find(|row| row["projectId"] == pid && row["sessionId"] == sid)
        .and_then(|row| row.get("queuedPromptCount"))
        .and_then(Value::as_u64)
        .unwrap_or(0);
    assert_eq!(
        refreshed_queued, 1,
        "external write after unrelated pooled write must be observed on bounded re-anchor"
    );

    // 3. A non-stopped pinned session in a parked recent project (`P-recent-00`) must NOT trigger
    // the uncached keyed fallback on subsequent builds because `missing_capped` is scoped to
    // active presentation projects.
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let parked_dir = temp.path().join("recent-00");
        db.execute(
            "INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, isPinned, \
             providerStateJson, zmxName, cwd, agentId, launchSettingsJson, runtimeSettingsJson, \
             createdAt, updatedAt, lastActiveAt) \
             VALUES ('P-recent-00', 'G-parked-missing-pin', 'agent', 'Parked Missing Pin', 'missing', 1, \
             '{\"lifecycleState\":\"missing\",\"provider\":\"zmx\"}', 'S7k-P-recent-00-G-parked-missing-pin', ?1, 'claude', \
             '{}', '{}', ?2, ?2, ?2)",
            params![parked_dir.to_string_lossy().as_ref(), now],
        )
        .expect("insert parked missing pin");
    }
    // Counts the fallback itself. The number of snapshot builds also moves when a test running
    // beside this one changes an overlay or fills the snapshot cache, which all of them share.
    let fallbacks_before = keyed_fallbacks_for_test(&state);
    for _ in 0..2 {
        let _ = build_summary_for_test(state.clone(), shape)
            .await
            .expect("build with parked pin");
    }
    assert_eq!(
        keyed_fallbacks_for_test(&state),
        fallbacks_before,
        "pinned/missing row in a parked recent project must not trigger keyed snapshot fallback"
    );

    // 4. Global Actions read failure must deliver full inventory omitting optional HUD fields AND
    // must NOT cache the degraded build into the shared slot.
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        db.execute("DROP TABLE global_sidebar_commands", [])
            .expect("drop global_sidebar_commands");
    }
    let resilient = shared_summary_for_test(&state, shape)
        .await
        .expect("session list must still build when global_sidebar_commands read fails");
    assert_eq!(
        resilient["sessions"].as_array().map(Vec::len),
        Some(64),
        "all active sessions must still be delivered when Global Actions read fails"
    );
    assert!(
        resilient.get("globalQuickActions").is_none(),
        "optional HUD fields should be omitted on Global Actions error"
    );
    assert!(
        !slot_is_cached_for_test(&state, shape).await,
        "degraded HUD build must not be cached into the shared slot"
    );
}

/// The first frame that brings a list on a new socket.
async fn first_list_frame(client: &mut WsClient) -> Value {
    while let Some(frame) = next_json_frame(client, Duration::from_secs(10)).await {
        if frame["type"] == "sessionsListSummary" || frame["type"] == "sessionsListResumed" {
            return frame;
        }
    }
    panic!("the socket sent no list");
}

fn position_query(frame: &Value) -> String {
    format!(
        "&iconRefs=1&listPosition={}.{}",
        frame["position"]["epoch"].as_str().expect("epoch"),
        frame["position"]["version"].as_u64().expect("version"),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_phone_that_comes_back_gets_only_what_changed() {
    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (_project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());
    let (addr, _counters) = start_counted_server(state.clone()).await;

    let mut client = connect_sessions_list(addr, &state.auth_token, "&iconRefs=1").await;
    let whole = first_list_frame(&mut client).await;
    assert_eq!(whole["type"], "sessionsListSummary");
    drop(client);

    // One session changes while the phone is away.
    let (project_id, session_id) = active_sessions[0].clone();
    {
        let db = open_gxserver_database(&state.paths).expect("db");
        let repository =
            crate::domain::DomainRepository::new(&db, state.metadata.server_id.as_str());
        let change = json!({
            "projectId": project_id,
            "sessionId": session_id,
            "title": "Renamed while away",
        });
        repository
            .update_session(change.as_object().expect("params"))
            .expect("rename");
    }

    let mut client = connect_sessions_list(addr, &state.auth_token, &position_query(&whole)).await;
    let resumed = first_list_frame(&mut client).await;
    assert_eq!(resumed["type"], "sessionsListResumed", "{resumed}");
    assert_eq!(resumed["seq"], 1);
    let changed: Vec<&str> = resumed["upsert"]
        .as_array()
        .expect("the changed row")
        .iter()
        .filter_map(|row| row["sessionId"].as_str())
        .collect();
    assert_eq!(changed, [session_id.as_str()]);
    assert!(resumed["summary"].is_null());
    assert!(
        resumed.to_string().len() * 10 < whole.to_string().len(),
        "what changed must be far smaller than the list"
    );
    drop(client);

    // A position of another gxserver run, and one of another list shape: the whole list, as before.
    for query in [
        "&iconRefs=1&listPosition=before-the-restart.3".to_string(),
        position_query(&whole).replace("&iconRefs=1", ""),
        "&iconRefs=1&listPosition=nonsense".to_string(),
    ] {
        let mut client = connect_sessions_list(addr, &state.auth_token, &query).await;
        let frame = first_list_frame(&mut client).await;
        assert_eq!(frame["type"], "sessionsListSummary", "{query}");
        assert_eq!(
            frame["summary"]["sessions"].as_array().map(Vec::len),
            Some(64)
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_finished_list_is_the_one_the_stream_sends() {
    use crate::server::sessions_list_stream::READ_MOBILE_SUMMARY_ENDPOINT;

    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let _ = seed_realistic_64_chat_fixture(&state, temp.path());
    let (addr, _counters) = start_counted_server(state.clone()).await;
    let mut client = connect_sessions_list(addr, &state.auth_token, "&iconRefs=1").await;
    let mut pushed = first_list_frame(&mut client).await["summary"].take();

    let ask = |token: Option<&str>| {
        let mut request = Request::builder()
            .method("POST")
            .uri(READ_MOBILE_SUMMARY_ENDPOINT)
            .header("content-type", "application/json")
            .header(
                crate::constants::GXSERVER_PROTOCOL_HEADER,
                GXSERVER_PROTOCOL_VERSION.to_string(),
            );
        if let Some(token) = token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let request = request
            .body(Body::from(
                json!({ "params": { "iconRefs": true }, "protocolVersion": GXSERVER_PROTOCOL_VERSION })
                    .to_string(),
            ))
            .expect("request");
        super::super::http_dispatch::handle_http_request(state.clone(), request)
    };
    let refused = ask(None).await.expect("an answer");
    assert_eq!(refused.status().as_u16(), 401);
    let answer = ask(Some(&state.auth_token)).await.expect("an answer");
    assert_eq!(answer.status().as_u16(), 200);
    let bytes = axum::body::to_bytes(answer.into_body(), usize::MAX)
        .await
        .expect("body");
    let mut answer: Value = serde_json::from_slice(&bytes).expect("json");
    let mut summary = answer["result"]["summary"].take();
    for list in [&mut pushed, &mut summary] {
        list.as_object_mut().expect("a list").remove("revision");
    }
    assert_eq!(summary, pushed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_list_does_not_wait_for_a_database_that_takes_no_writes() {
    let _guard = super::presentation_overlay_test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let (_project_ids, active_sessions) = seed_realistic_64_chat_fixture(&state, temp.path());
    let (project_id, session_id) = active_sessions[0].clone();
    // A row whose folder is missing: the list's repairs write it.
    open_gxserver_database(&state.paths)
        .expect("db")
        .execute(
            "UPDATE sessions SET cwd = NULL WHERE projectId = ?1 AND sessionId = ?2",
            params![project_id, session_id],
        )
        .expect("clear the folder");
    let writer = rusqlite::Connection::open(&state.paths.state_db_file).expect("second writer");
    writer
        .execute_batch("BEGIN IMMEDIATE")
        .expect("hold writes");

    let (addr, _counters) = start_counted_server(state.clone()).await;
    let started = Instant::now();
    let mut client = connect_sessions_list(addr, &state.auth_token, "&iconRefs=1").await;
    let frame = first_list_frame(&mut client).await;
    let waited = started.elapsed();
    assert_eq!(
        frame["summary"]["sessions"].as_array().map(Vec::len),
        Some(64)
    );
    // A write gives up after 5 seconds at the soonest (storage/fair_busy.rs).
    assert!(waited < Duration::from_secs(4), "{waited:?}");
    // The run that waits for the database is still the one everybody joins.
    let joined = repair_rows_beside(&state, "test", Duration::from_millis(300));
    assert_eq!(joined, None, "the repairs were taken for finished");

    // The repairs still happen, once the database takes writes again.
    writer.execute_batch("ROLLBACK").expect("let writes go on");
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let folder: Option<String> = open_gxserver_database(&state.paths)
            .expect("db")
            .query_row(
                "SELECT cwd FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
                params![project_id, session_id],
                |row| row.get(0),
            )
            .expect("the row");
        if folder.is_some() {
            break;
        }
        assert!(Instant::now() < deadline, "the folder was never repaired");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
