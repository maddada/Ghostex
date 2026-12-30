//! Issue #3387: a slow OpenCode history must never hold up another coordinator's work item
//! changes, Inbox reads (including lead-linked OpenCode sessions), or the supervisor pass, and a
//! sleeping OpenCode thread whose turn ends in OpenCode's service must still deliver its finished
//! report.

use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TEST: &str = "server::tests::opencode_coordinator_lock::slow_opencode_never_blocks_coordinators_inbox_or_sleeping_reports";
const CHILD: &str = "GX_TEST_OPENCODE_COORDINATOR_LOCK_CHILD";

struct StandInConversation {
    pages: Vec<Vec<Value>>,
    updated_at: i64,
    idle_at: Option<i64>,
    working: bool,
    /// The turn waits for an approval.
    asks_permission: bool,
    page_delay: Duration,
}

struct StandInOpenCode {
    conversations: Arc<Mutex<std::collections::HashMap<String, StandInConversation>>>,
    stop: Arc<AtomicBool>,
    port: u16,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl StandInOpenCode {
    fn start(
        conversations: std::collections::HashMap<String, StandInConversation>,
        state_home: &std::path::Path,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stand-in opencode");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("addr").port();
        let oc_state = state_home.join("opencode");
        std::fs::create_dir_all(&oc_state).expect("opencode state dir");
        std::fs::write(
            oc_state.join("service.json"),
            json!({
                "url": format!("http://127.0.0.1:{port}"),
                "password": "standin-password",
            })
            .to_string(),
        )
        .expect("service.json");
        let conversations = Arc::new(Mutex::new(conversations));
        let stop = Arc::new(AtomicBool::new(false));
        let srv_conv = conversations.clone();
        let srv_stop = stop.clone();
        let thread = std::thread::spawn(move || {
            while !srv_stop.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let convs = srv_conv.clone();
                        std::thread::spawn(move || {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                            let Ok(cloned) = stream.try_clone() else {
                                return;
                            };
                            let mut reader = BufReader::new(cloned);
                            let mut request_line = String::new();
                            if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                                return;
                            }
                            loop {
                                let mut header = String::new();
                                if reader.read_line(&mut header).unwrap_or(0) == 0
                                    || header == "\r\n"
                                    || header == "\n"
                                {
                                    break;
                                }
                            }
                            let path = request_line.split_whitespace().nth(1).unwrap_or("/");
                            if path == "/api/event" {
                                let _ = stream.write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\n\r\ndata: {\"type\":\"server.connected\",\"data\":{}}\n\n",
                                );
                                let _ = stream.flush();
                                std::thread::sleep(Duration::from_secs(10));
                                return;
                            }
                            let (body, delay) = {
                                let map = convs.lock().expect("lock conversations");
                                if path == "/api/session/active" {
                                    let mut active = serde_json::Map::new();
                                    for (id, conv) in map.iter() {
                                        if conv.working {
                                            active.insert(id.clone(), json!({}));
                                        }
                                    }
                                    (json!({"data": Value::Object(active)}), Duration::ZERO)
                                } else if let Some(rest) = path.strip_prefix("/api/session/") {
                                    let sid = rest.split(['/', '?']).next().unwrap_or("");
                                    let suffix = &rest[sid.len()..];
                                    if let Some(conv) = map.get(sid) {
                                        if suffix.is_empty() {
                                            let mut time = json!({
                                                "created": 1_000,
                                                "updated": conv.updated_at,
                                            });
                                            if let Some(idle) = conv.idle_at {
                                                time["idle"] = json!(idle);
                                            }
                                            (
                                                json!({"data": {"id": sid, "time": time}}),
                                                Duration::ZERO,
                                            )
                                        } else if suffix == "/permission" && conv.asks_permission {
                                            (
                                                json!({"data": [{"id": "per_1", "sessionID": sid}]}),
                                                Duration::ZERO,
                                            )
                                        } else if suffix == "/permission" || suffix == "/form" {
                                            (json!({"data": []}), Duration::ZERO)
                                        } else if let Some(query) = suffix.strip_prefix("/message")
                                        {
                                            let page_index = query
                                                .split("cursor=")
                                                .nth(1)
                                                .and_then(|c| c.split('&').next())
                                                .and_then(|c| c.parse::<usize>().ok())
                                                .unwrap_or(0);
                                            let rows = conv
                                                .pages
                                                .get(page_index)
                                                .cloned()
                                                .unwrap_or_default();
                                            let cursor = if page_index + 1 < conv.pages.len() {
                                                json!({"next": (page_index + 1).to_string()})
                                            } else {
                                                json!({})
                                            };
                                            (
                                                json!({"data": rows, "cursor": cursor}),
                                                conv.page_delay,
                                            )
                                        } else {
                                            (json!({"data": {}}), Duration::ZERO)
                                        }
                                    } else {
                                        (json!({"data": {}}), Duration::ZERO)
                                    }
                                } else {
                                    (json!({"data": {}}), Duration::ZERO)
                                }
                            };
                            if !delay.is_zero() {
                                std::thread::sleep(delay);
                            }
                            let payload = body.to_string();
                            let response = format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                payload.len(),
                                payload
                            );
                            let _ = stream.write_all(response.as_bytes());
                        });
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            conversations,
            stop,
            port,
            thread: Some(thread),
        }
    }
}

impl Drop for StandInOpenCode {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn create_agent_session(
    repository: &DomainRepository<'_>,
    project_id: &str,
    agent_id: &str,
    title: &str,
    lifecycle: &str,
    opencode_sid: Option<&str>,
) -> String {
    let mut runtime = json!({ "agentName": agent_id });
    if let Some(sid) = opencode_sid {
        runtime["agentSessionId"] = json!(sid);
    }
    let session = repository
        .create_session(
            json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": agent_id,
                "title": title,
                "lifecycleState": lifecycle,
                "runtimeSettings": runtime,
            })
            .as_object()
            .expect("session params"),
            false,
        )
        .expect("create session");
    session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

/// Runs background passes until `done`. A pass leaves out a chat that another thread reads just
/// then, so one pass alone proves nothing.
fn refresh_until(state: &AppState, what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !done() {
        if Instant::now() >= deadline {
            let reads: Vec<String> =
                crate::server::coordinator_runtime::collect_followed_opencode_targets(state)
                    .into_iter()
                    .map(|target| {
                        let id = target.conversation_id;
                        format!(
                            "{id}: priority {:?}, small read {:?}, full read {:?}, file {:?}",
                            crate::session_chat_opencode::background_retry_priority(&id),
                            crate::session_chat_opencode::lead_summary(&id, true)
                                .map(|summary| (summary.working, summary.info)),
                            crate::session_chat_opencode::refresh_mirror_background(&id),
                            std::fs::metadata(crate::session_chat_opencode::mirror_path(&id))
                                .map(|file| file.len()),
                        )
                    })
                    .collect();
            panic!("{what} never happened:\n{}", reads.join("\n"));
        }
        // (skip, priority, failures); (true, 3, 0) is a chat another thread reads right now.
        let before: Vec<_> =
            crate::server::coordinator_runtime::collect_followed_opencode_targets(state)
                .into_iter()
                .map(|target| {
                    let id = target.conversation_id;
                    let priority = crate::session_chat_opencode::background_retry_priority(&id);
                    (id, priority)
                })
                .collect();
        let updated = crate::server::coordinator_runtime::refresh_followed_opencode_mirrors(
            state,
            &AtomicBool::new(false),
        );
        if !done() {
            eprintln!("not yet {what}: this pass wrote {updated} files, before it {before:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Whether the file of conversation `id` holds `text`.
fn file_holds(id: &str, text: &str) -> bool {
    std::fs::read_to_string(crate::session_chat_opencode::mirror_path(id))
        .is_ok_and(|file| file.contains(text))
}

#[test]
fn slow_opencode_never_blocks_coordinators_inbox_or_sleeping_reports() {
    // In a process of its own: `rebuild_log()`, the OpenCode event stream and the mirror cache are
    // one per process. Its folders are the temporary home every test process gets before `main`
    // (test_home.rs), which also drops any `XDG_*` a parent would hand it.
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .env(CHILD, "1")
            .args(["--exact", TEST, "--nocapture"])
            .output()
            .expect("run child test");
        let (stdout, stderr) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "child failed:\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        return;
    }

    let gx_home = crate::test_home::path().to_path_buf();
    let state_home = crate::resume_lookup::home_dir().join(".local/state");
    assert_eq!(
        crate::session_chat_opencode::state_directory(),
        state_home.join("opencode"),
        "the stand-in must be the only OpenCode this process can find"
    );

    // Build 12 slow pages (12 * 180ms = ~2.16s per full fetch) for sleeping, working, and
    // lead-linked OpenCode conversations.
    let slow_pages = |prefix: &str| -> Vec<Vec<Value>> {
        (0..12)
            .map(|p| {
                vec![json!({
                    "id": format!("msg_{prefix}_{p}"),
                    "type": "user",
                    "text": format!("Slow page {p}"),
                    "time": {"created": 1_000 + p as i64 * 10}
                })]
            })
            .collect()
    };
    let oc_sleep = "ses_oc_sleep_3387";
    let oc_work = "ses_oc_work_3387";
    let oc_lead = "ses_oc_lead_3387";
    let mut conversations = std::collections::HashMap::new();
    conversations.insert(
        oc_sleep.to_string(),
        StandInConversation {
            pages: slow_pages("sleep"),
            updated_at: 2_000,
            idle_at: None,
            working: true,
            asks_permission: false,
            page_delay: Duration::from_millis(180),
        },
    );
    conversations.insert(
        oc_work.to_string(),
        StandInConversation {
            pages: slow_pages("work"),
            updated_at: 2_000,
            idle_at: None,
            working: true,
            asks_permission: false,
            page_delay: Duration::from_millis(180),
        },
    );
    conversations.insert(
        oc_lead.to_string(),
        StandInConversation {
            pages: slow_pages("lead"),
            updated_at: 2_000,
            idle_at: None,
            working: true,
            asks_permission: false,
            page_delay: Duration::from_millis(180),
        },
    );
    let standin = StandInOpenCode::start(conversations, &state_home);
    let _ = standin.port;

    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let state = test_app_state(get_gxserver_paths(Some(gx_home.clone())));
            let db = open_gxserver_database(&state.paths).expect("db");
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let project = repository
                .create_project(
                    json!({ "name": "Demo", "path": gx_home })
                        .as_object()
                        .expect("project params"),
                )
                .expect("project");
            let project_id = project["projectId"].as_str().expect("projectId").to_string();

            // Two coordinators: Coord A owns a sleeping OpenCode thread and a working OpenCode
            // thread; Coord B is an unrelated coordinator that must stay fast.
            let coord_a = create_agent_session(&repository, &project_id, "claude", "Coord A", "running", None);
            let coord_b = create_agent_session(&repository, &project_id, "claude", "Coord B", "running", None);
            crate::coordinators::insert_coordinator(&db, &project_id, &coord_a, "", "").expect("coord A");
            crate::coordinators::insert_coordinator(&db, &project_id, &coord_b, "", "").expect("coord B");

            let thread_sleep = create_agent_session(
                &repository,
                &project_id,
                "opencode",
                "Sleeping OC",
                "sleeping",
                Some(oc_sleep),
            );
            let thread_work = create_agent_session(
                &repository,
                &project_id,
                "opencode",
                "Working OC",
                "running",
                Some(oc_work),
            );
            crate::coordinators::link_thread(
                &db,
                &project_id,
                &thread_sleep,
                &project_id,
                &coord_a,
                "Long sleeping OpenCode task",
            )
            .expect("link sleeping thread");
            crate::coordinators::set_thread_observed_working(&db, &project_id, &thread_sleep)
                .expect("observed working");
            crate::coordinators::link_thread(
                &db,
                &project_id,
                &thread_work,
                &project_id,
                &coord_a,
                "Long working OpenCode task",
            )
            .expect("link working thread");

            // Lead session leading a slow OpenCode worker (tests the second `panels()` lock).
            let lead_sess = create_agent_session(&repository, &project_id, "claude", "Lead", "running", None);
            let lead_worker = create_agent_session(
                &repository,
                &project_id,
                "opencode",
                "Lead OC Worker",
                "running",
                Some(oc_lead),
            );
            crate::agents::lead_links::link_checked(
                &db,
                false,
                &(project_id.clone(), lead_worker.clone()),
                &(project_id.clone(), lead_sess.clone()),
                false,
            )
            .expect("link lead worker");

            // Kick off a slow background OpenCode mirror refresh on its own thread (takes ~9s for
            // all 3 slow conversations) so the slow HTTP fetch is actively running concurrently.
            let bg_state = state.clone();
            let bg_stop = Arc::new(AtomicBool::new(false));
            let bg_stop_child = bg_stop.clone();
            let bg_handle = std::thread::spawn(move || {
                crate::server::coordinator_runtime::refresh_followed_opencode_mirrors(
                    &bg_state,
                    &bg_stop_child,
                )
            });
            std::thread::sleep(Duration::from_millis(120));

            // 1. Adding a work item on Coord B must answer immediately (never wait on Coord A's
            //    slow OpenCode history under `rebuild_log()`).
            let add_started = Instant::now();
            let add_resp = route_http(
                state.clone(),
                rpc_request(
                    "/api/coordinatorWork",
                    &state.auth_token,
                    json!({
                        "params": {
                            "op": "add",
                            "projectId": project_id,
                            "sessionId": coord_b,
                            "title": "Fast work item while OpenCode fetches"
                        }
                    }),
                ),
                "req-add-item".to_string(),
            )
            .await;
            assert_eq!(add_resp.response.status(), StatusCode::OK);
            assert!(
                add_started.elapsed() < Duration::from_millis(750),
                "adding a work item to Coord B waited {:?} during slow OpenCode fetch",
                add_started.elapsed()
            );

            // 2. Reading the Inbox must answer immediately even with a slow lead-linked OpenCode
            //    session (never wait under `panels()`).
            let inbox_started = Instant::now();
            let inbox_resp = route_http(
                state.clone(),
                rpc_request("/api/readInbox", &state.auth_token, json!({ "params": {} })),
                "req-read-inbox".to_string(),
            )
            .await;
            assert_eq!(inbox_resp.response.status(), StatusCode::OK);
            assert!(
                inbox_started.elapsed() < Duration::from_millis(750),
                "reading the Inbox waited {:?} during slow OpenCode lead fetch",
                inbox_started.elapsed()
            );

            // 3. The supervisor tick must complete immediately without blocking on OpenCode HTTP.
            let memory = Mutex::new(crate::server::coordinator_runtime::SupervisorMemory::default());
            let tick_started = Instant::now();
            let _ = crate::server::coordinator_runtime::tick(&state, &memory);
            assert!(
                tick_started.elapsed() < Duration::from_millis(750),
                "supervisor tick waited {:?} during slow OpenCode fetch",
                tick_started.elapsed()
            );

            // Stop the slow background pass cleanly before testing sleeping-thread completion.
            bg_stop.store(true, Ordering::Release);
            let _ = bg_handle.join();

            // 4. Verify `collect_followed_opencode_targets` includes the sleeping OpenCode thread,
            //    the working OpenCode thread, and the lead-linked OpenCode session.
            let target_ids: std::collections::BTreeSet<String> =
                crate::server::coordinator_runtime::collect_followed_opencode_targets(&state)
                    .into_iter()
                    .map(|t| t.conversation_id)
                    .collect();
            assert!(target_ids.contains(oc_sleep), "sleeping thread must stay watched: {target_ids:?}");
            assert!(target_ids.contains(oc_work), "working thread must stay watched: {target_ids:?}");
            assert!(target_ids.contains(oc_lead), "lead-linked worker must stay watched: {target_ids:?}");

            // 5. Sleeping OpenCode thread finishes its turn in OpenCode's service (no terminal
            //    wake): background refresh writes the completed mirror, and supervision emits
            //    `ReportKind::Finished { cut_off: false }` with the final reply readable locally.
            let finished_at = chrono::Utc::now().timestamp_millis() + 5_000;
            {
                let mut map = standin.conversations.lock().unwrap();
                for conv in map.values_mut() {
                    conv.page_delay = Duration::ZERO;
                }
                let sleeping = map.get_mut(oc_sleep).unwrap();
                sleeping.working = false;
                sleeping.updated_at = finished_at;
                sleeping.idle_at = Some(finished_at);
                sleeping.pages = vec![vec![
                    json!({
                        "id": "msg_sleep_u",
                        "type": "user",
                        "text": "Finish the sleeping task",
                        "time": {"created": finished_at - 1_000}
                    }),
                    json!({
                        "id": "msg_sleep_a",
                        "type": "assistant",
                        "time": {"created": finished_at - 200, "completed": finished_at},
                        "content": [
                            {"type": "tool", "id": "call_1", "name": "edit", "state": {"status": "completed", "input": {"file_path": "src/main.rs"}, "content": [{"type": "text", "text": "ok"}]}},
                            {"type": "text", "text": "SLEEPING_OPENCODE_FINISHED_REPORT"}
                        ]
                    }),
                    json!({
                        "id": "msg_sleep_idle",
                        "type": "idle",
                        "outcome": "completed",
                        "time": {"created": finished_at}
                    }),
                ]];
            }
            crate::session_chat_opencode::invalidate(oc_sleep);
            refresh_until(&state, "the finished turn in the file", || {
                file_holds(oc_sleep, "SLEEPING_OPENCODE_FINISHED_REPORT")
            });

            // Confirm `turn_work` reads the completed turn's tool count from disk.
            let sleeping_session = repository
                .get_session(&project_id, &thread_sleep)
                .expect("read sleeping session")
                .expect("sleeping session exists");
            let work = crate::coordinators::turn_work_for_test(
                &(project_id.clone(), thread_sleep.clone()),
                &sleeping_session,
            )
            .expect("turnWork from disk mirror");
            assert_eq!(work.tool_calls, 1);
            assert_eq!(work.files, 1);

            // Confirm the supervisor emits `Finished { cut_off: false }` after FINISH_STABILITY_MS
            // and the local reply reader sees the finished message.
            let fresh_memory =
                Mutex::new(crate::server::coordinator_runtime::SupervisorMemory::default());
            let _ = crate::server::coordinator_runtime::tick(&state, &fresh_memory);
            std::thread::sleep(Duration::from_millis(4_100));
            let output = crate::server::coordinator_runtime::tick(&state, &fresh_memory);
            let finished = output.deliveries.iter().flat_map(|d| d.items.iter()).find_map(
                |item| match item {
                    crate::server::coordinator_runtime::DeliveryItem::Report { report, .. }
                        if report.thread.session_id == thread_sleep =>
                    {
                        match report.kind {
                            crate::server::coordinator_runtime::ReportKind::Finished { cut_off } => {
                                Some(cut_off)
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                },
            );
            assert_eq!(
                finished,
                Some(false),
                "sleeping OpenCode thread that finished in the service must report Finished (not cut off)"
            );
            match crate::notification_feed::body::finished_turn_reply_local(&sleeping_session, None) {
                crate::notification_feed::body::FinishedTurnReply::New(text) => {
                    assert!(
                        text.contains("SLEEPING_OPENCODE_FINISHED_REPORT"),
                        "unexpected reply text: {text}"
                    );
                }
                _ => panic!("expected New finished turn reply from local mirror"),
            }

            // 6. A finished turn's report waits for a read that began after the turn's end (#3387):
            //    neither an interim line nor the turn before may go out as its reply.
            use crate::notification_feed::body::FinishedTurnReply;
            use crate::session_chat_opencode::age_unreachable_for_test;
            use crate::server::coordinator_runtime::{
                age_opencode_wait_for_test, delivery_reply_status_for_test, forget_opencode_wait,
                take_opencode_settlement, OpenCodeSettlement,
            };
            let sleep_key = (project_id.clone(), thread_sleep.clone());
            let deliver_sleeping = |reported_ms: i64| {
                delivery_reply_status_for_test(
                    &sleeping_session,
                    &sleep_key,
                    Some(reported_ms),
                    Some(reported_ms),
                    false,
                )
            };
            let reported_ms = finished_at + 100;
            let turn2_at = reported_ms + 2_000;
            {
                let mut map = standin.conversations.lock().unwrap();
                let sleeping = map.get_mut(oc_sleep).unwrap();
                sleeping.working = true;
                sleeping.updated_at = turn2_at - 300;
                sleeping.pages[0].push(json!({
                    "id": "msg_sleep_u2",
                    "type": "user",
                    "text": "Second turn",
                    "time": {"created": turn2_at - 500}
                }));
                sleeping.pages[0].push(json!({
                    "id": "msg_sleep_a2",
                    "type": "assistant",
                    "time": {"created": turn2_at - 400},
                    "content": [{"type": "text", "text": "INTERIM_LINE_RUNNING_TESTS"}]
                }));
            }
            crate::session_chat_opencode::invalidate(oc_sleep);
            refresh_until(&state, "the interim line in the file", || {
                file_holds(oc_sleep, "INTERIM_LINE")
            });
            assert!(
                matches!(
                    crate::notification_feed::body::finished_turn_reply_local(
                        &sleeping_session,
                        Some(reported_ms),
                    ),
                    FinishedTurnReply::New(text) if text.contains("INTERIM_LINE")
                ),
                "the file alone reads as a new reply"
            );
            {
                let mut map = standin.conversations.lock().unwrap();
                let sleeping = map.get_mut(oc_sleep).unwrap();
                sleeping.working = false;
                sleeping.updated_at = turn2_at;
                sleeping.idle_at = Some(turn2_at);
                sleeping.pages[0].push(json!({
                    "id": "msg_sleep_a3",
                    "type": "assistant",
                    "time": {"created": turn2_at - 100, "completed": turn2_at},
                    "content": [{"type": "text", "text": "SLEEPING_OPENCODE_TURN_2_REPORT"}]
                }));
                sleeping.pages[0].push(json!({
                    "id": "msg_sleep_idle2",
                    "type": "idle",
                    "outcome": "completed",
                    "time": {"created": turn2_at}
                }));
            }
            let asked = Instant::now();
            for _ in 0..3 {
                let early = deliver_sleeping(reported_ms);
                assert!(early.is_none(), "nothing goes out before the final text: {early:?}");
            }
            assert!(
                asked.elapsed() < Duration::from_millis(500),
                "a waiting report must not hold its coordinator's line on OpenCode"
            );
            refresh_until(&state, "a report after the final read", || {
                deliver_sleeping(reported_ms).is_some()
            });
            match deliver_sleeping(reported_ms) {
                Some(FinishedTurnReply::New(text)) => {
                    assert!(text.contains("SLEEPING_OPENCODE_TURN_2_REPORT"), "{text}")
                }
                other => panic!("expected the final reply after its read, got {other:?}"),
            }
            assert_eq!(
                take_opencode_settlement(&sleep_key),
                Some(OpenCodeSettlement::TurnEnd(turn2_at)),
                "a turn right after that read stays news"
            );

            // A read that changed nothing answers a waiting report too.
            let nothing_new_ms = turn2_at + 100;
            assert!(deliver_sleeping(nothing_new_ms).is_none());
            refresh_until(&state, "an answer from a read without changes", || {
                deliver_sleeping(nothing_new_ms).is_some()
            });
            assert!(matches!(
                deliver_sleeping(nothing_new_ms),
                Some(FinishedTurnReply::AlreadyReported)
            ));
            forget_opencode_wait(&sleep_key);

            // A thread asleep in the middle of its turn: waited for while OpenCode goes on with it,
            // but not for ever, and not at all while the turn waits for an approval.
            let work_key = (project_id.clone(), thread_work.clone());
            let working_session = repository
                .get_session(&project_id, &thread_work)
                .expect("read working session")
                .expect("working session exists");
            let deliver_cut_off = || {
                delivery_reply_status_for_test(&working_session, &work_key, None, None, true)
            };
            {
                let mut map = standin.conversations.lock().unwrap();
                let working = map.get_mut(oc_work).unwrap();
                working.working = true;
                working.page_delay = Duration::ZERO;
                working.updated_at += 1_000;
            }
            crate::session_chat_opencode::invalidate(oc_work);
            assert!(deliver_cut_off().is_none());
            // Written after the report asked, so the read that brings it began after that.
            standin
                .conversations
                .lock()
                .unwrap()
                .get_mut(oc_work)
                .unwrap()
                .pages
                .push(vec![json!({
                    "id": "msg_work_on",
                    "type": "user",
                    "text": "WORK_GOES_ON",
                    "time": {"created": 3_000}
                })]);
            refresh_until(&state, "a read of the working turn", || {
                file_holds(oc_work, "WORK_GOES_ON")
            });
            assert!(deliver_cut_off().is_none(), "OpenCode still works on it");
            age_opencode_wait_for_test(&work_key, Duration::from_secs(29 * 60));
            assert!(deliver_cut_off().is_none());
            age_opencode_wait_for_test(&work_key, Duration::from_secs(2 * 60));
            assert!(deliver_cut_off().is_some(), "reported as cut off after 30 minutes");
            forget_opencode_wait(&work_key);
            {
                let mut map = standin.conversations.lock().unwrap();
                let working = map.get_mut(oc_work).unwrap();
                working.asks_permission = true;
                working.updated_at += 1_000;
            }
            assert!(deliver_cut_off().is_none());
            refresh_until(&state, "a report of the open approval", || {
                deliver_cut_off().is_some()
            });
            forget_opencode_wait(&work_key);

            // 7. OpenCode is gone: the coordinator still hears that the turn finished, and what
            //    the thread wrote stays news for its next report.
            let deliver_working = || {
                delivery_reply_status_for_test(&working_session, &work_key, None, None, false)
            };
            drop(standin);
            assert!(deliver_working().is_none());
            refresh_until(&state, "a failed read of the working chat", || {
                age_unreachable_for_test(oc_work, Duration::ZERO)
            });
            age_opencode_wait_for_test(&work_key, Duration::from_secs(120));
            assert!(
                deliver_working().is_none(),
                "one failed request after a long read is no reason to give up"
            );
            age_unreachable_for_test(oc_work, Duration::from_secs(61));
            assert!(matches!(deliver_working(), Some(FinishedTurnReply::Unreadable)));
            assert_eq!(
                take_opencode_settlement(&work_key),
                Some(OpenCodeSettlement::Unread)
            );

            // The other thread's end had been read before OpenCode went, so its words still go
            // out, and count as reported only up to that turn's end.
            assert!(deliver_sleeping(reported_ms).is_none());
            refresh_until(&state, "a failed read of the sleeping chat", || {
                age_unreachable_for_test(oc_sleep, Duration::ZERO)
            });
            age_opencode_wait_for_test(&sleep_key, Duration::from_secs(61));
            age_unreachable_for_test(oc_sleep, Duration::from_secs(61));
            assert!(matches!(
                deliver_sleeping(reported_ms),
                Some(FinishedTurnReply::New(text)) if text.contains("TURN_2_REPORT")
            ));
            assert_eq!(
                take_opencode_settlement(&sleep_key),
                Some(OpenCodeSettlement::TurnEnd(turn2_at))
            );

            // A turn after that one ran without OpenCode ever answering: the file still ends at
            // the reported turn, which must not settle the new one silently.
            assert!(deliver_sleeping(turn2_at + 100).is_none());
            age_opencode_wait_for_test(&sleep_key, Duration::from_secs(61));
            assert!(matches!(
                deliver_sleeping(turn2_at + 100),
                Some(FinishedTurnReply::Unreadable)
            ));
            assert_eq!(
                take_opencode_settlement(&sleep_key),
                Some(OpenCodeSettlement::Unread)
            );
        });
}
