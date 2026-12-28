//! Concurrency and lock-contention tests for `/api/ingestAgentHookEvent`.
//!
//! Proves that concurrent SQLite write contention never drops agent hook events,
//! preserves per-chat event ordering, avoids double-counting on retry, and
//! releases `fair_busy` turns immediately even after read-only transactions.

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Barrier,
};
use std::time::{Duration, Instant};

use super::*;
use crate::domain::DomainRepository;
use crate::paths::get_gxserver_paths;
use crate::storage::open_gxserver_database;

fn insert_stand_in_session(
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    runtime_settings_json: &str,
) {
    db.execute(
        r#"
        INSERT INTO sessions (
          projectId, sessionId, kind, title, lifecycleState, providerStateJson,
          zmxName, agentId, launchSettingsJson, runtimeSettingsJson,
          createdAt, updatedAt
        )
        VALUES (?1, ?2, 'terminal', ?3, 'running', '{}', ?4, 'claude', '{}', ?5, ?6, ?6)
        "#,
        rusqlite::params![
            project_id,
            session_id,
            format!("Chat {session_id}"),
            format!("S7k-{project_id}-{session_id}"),
            runtime_settings_json,
            "2026-12-27T00:00:00.000Z",
        ],
    )
    .expect("insert stand-in session");
}

fn insert_stand_in_project(db: &rusqlite::Connection, project_id: &str, path: &str) {
    db.execute(
        r#"
        INSERT INTO projects (projectId, name, path, createdAt, updatedAt)
        VALUES (?1, ?2, ?3, ?4, ?4)
        "#,
        rusqlite::params![
            project_id,
            format!("Project {project_id}"),
            path,
            "2026-12-27T00:00:00.000Z",
        ],
    )
    .expect("insert stand-in project");
}

fn hook_params(
    project_id: &str,
    session_id: &str,
    event_name: &str,
    status: &str,
    status_updated_at: Option<&str>,
) -> Map<String, Value> {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("sessionId".to_string(), json!(session_id));
    params.insert("agentName".to_string(), json!("claude"));
    params.insert("eventName".to_string(), json!(event_name));
    params.insert("status".to_string(), json!(status));
    if let Some(ts) = status_updated_at {
        params.insert("statusUpdatedAt".to_string(), json!(ts));
    }
    params
}

fn stored_activity(state: &AppState, project_id: &str, session_id: &str) -> Option<String> {
    let db = open_gxserver_database(&state.paths).expect("open db");
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let session = repository
        .get_session(project_id, session_id)
        .expect("get session")?;
    session
        .pointer("/runtimeSettings/agentActivity/activity")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn latency_summary(mut samples_ms: Vec<u128>) -> (u128, u128, u128) {
    if samples_ms.is_empty() {
        return (0, 0, 0);
    }
    samples_ms.sort_unstable();
    let p50 = samples_ms[samples_ms.len() / 2];
    let p95 = samples_ms[(samples_ms.len() * 95) / 100];
    let max = *samples_ms.last().unwrap_or(&0);
    (p50, p95, max)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sixty_four_chats_never_lose_hook_events_under_concurrent_writers() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());

    const CHAT_COUNT: usize = 64;
    let project_id = "P1hk0";
    {
        let db = open_gxserver_database(&paths).expect("open db");
        insert_stand_in_project(&db, project_id, temp.path().to_str().unwrap());
        for i in 0..CHAT_COUNT {
            insert_stand_in_session(&db, project_id, &format!("G{i:04}"), "{}");
        }
    }

    // Competing off-worker writers that continuously take `BEGIN IMMEDIATE` through `fair_busy`,
    // matching steady server write traffic (draft saves, coordinator ticks, presentation writes).
    let stop_writers = Arc::new(AtomicBool::new(false));
    let writers_ready = Arc::new(Barrier::new(5));
    let mut writer_handles = Vec::new();
    for worker_idx in 0..4 {
        let paths = paths.clone();
        let stop = Arc::clone(&stop_writers);
        let ready = Arc::clone(&writers_ready);
        writer_handles.push(std::thread::spawn(move || {
            let prev = crate::storage::set_off_worker(true);
            ready.wait();
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                if let Ok(db) = open_gxserver_database(&paths) {
                    if let Ok(tx) = rusqlite::Transaction::new_unchecked(
                        &db,
                        rusqlite::TransactionBehavior::Immediate,
                    ) {
                        let _ = tx.execute(
                            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
                             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
                            rusqlite::params![
                                format!("benchWriter.{worker_idx}"),
                                n.to_string(),
                                "2026-12-27T00:00:01.000Z",
                            ],
                        );
                        std::thread::sleep(Duration::from_millis(12));
                        let _ = tx.commit();
                    }
                }
                n += 1;
            }
            crate::storage::set_off_worker(prev);
        }));
    }

    writers_ready.wait();
    // Give competing writers a brief head start so the busy queue is active.
    tokio::time::sleep(Duration::from_millis(25)).await;

    let hook_barrier = Arc::new(Barrier::new(CHAT_COUNT));
    let mut hook_handles = Vec::with_capacity(CHAT_COUNT);
    for i in 0..CHAT_COUNT {
        let state = Arc::clone(&state);
        let barrier = Arc::clone(&hook_barrier);
        let session_id = format!("G{i:04}");
        hook_handles.push(tokio::task::spawn_blocking(move || {
            barrier.wait();
            let mut results = Vec::with_capacity(2);
            for (event_name, status, ts) in [
                ("UserPromptSubmit", "working", "2026-12-27T01:00:00.000Z"),
                ("Stop", "attention", "2026-12-27T01:00:05.000Z"),
            ] {
                let started = Instant::now();
                let routed = dispatch_agent_http_blocking(
                    &state,
                    "/api/ingestAgentHookEvent".to_string(),
                    format!("hook-{session_id}-{event_name}"),
                    hook_params(project_id, &session_id, event_name, status, Some(ts)),
                );
                results.push((routed.response.status(), started.elapsed().as_millis()));
            }
            results
        }));
    }

    let mut total_events = 0usize;
    let mut failed_events = 0usize;
    let mut latencies_ms = Vec::new();
    for handle in hook_handles {
        for (status, ms) in handle.await.expect("hook task") {
            total_events += 1;
            latencies_ms.push(ms);
            if status != StatusCode::OK {
                failed_events += 1;
            }
        }
    }

    stop_writers.store(true, Ordering::Relaxed);
    for handle in writer_handles {
        handle.join().expect("writer thread");
    }

    let mut settled_attention = 0usize;
    for i in 0..CHAT_COUNT {
        if stored_activity(&state, project_id, &format!("G{i:04}")).as_deref() == Some("attention")
        {
            settled_attention += 1;
        }
    }
    let (p50, p95, max) = latency_summary(latencies_ms);
    eprintln!(
        "[hook-ingest-bench] 64-chats-concurrent-writers: events={total_events} failed={failed_events} settled_attention={settled_attention}/{CHAT_COUNT} p50={p50}ms p95={p95}ms max={max}ms"
    );

    assert_eq!(
        failed_events, 0,
        "hook events must never fail under writer contention"
    );
    assert_eq!(
        settled_attention, CHAT_COUNT,
        "every stand-in chat must reach its final attention state"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn big_database_copy_preserves_all_hook_events_under_lock_contention() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());

    // Populate a large database copy (~8+ MB): 100 projects, 600 sessions with multi-KB
    // runtimeSettingsJson payloads, mimicking a heavily used state.db without touching any real DB.
    const PROJECT_COUNT: usize = 100;
    const SESSIONS_PER_PROJECT: usize = 6;
    const ACTIVE_CHATS: usize = 64;
    let filler = "x".repeat(10 * 1024);
    let large_runtime = json!({
        "agentName": "claude",
        "benchPadding": filler,
    })
    .to_string();

    {
        let db = open_gxserver_database(&paths).expect("open db");
        let tx =
            rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                .expect("bulk seed tx");
        for p in 0..PROJECT_COUNT {
            let pid = format!("P{p:04}");
            insert_stand_in_project(&tx, &pid, &format!("/tmp/big-db-project-{p}"));
            for s in 0..SESSIONS_PER_PROJECT {
                let sid = format!("G{:04}", p * SESSIONS_PER_PROJECT + s);
                insert_stand_in_session(&tx, &pid, &sid, &large_runtime);
            }
        }
        tx.commit().expect("commit bulk seed");
    }

    let db_bytes = std::fs::metadata(&paths.state_db_file)
        .map(|m| m.len())
        .unwrap_or(0);
    assert!(
        db_bytes >= 5 * 1024 * 1024,
        "expected a multi-MB database copy, got {db_bytes} bytes"
    );

    // Hold a single external write lock for 5.4s (past SQLite's 5s default HEAD_BUDGET),
    // mimicking a long maintenance / burst lock while 64 chats emit Stop hooks concurrently.
    let (lock_tx, lock_rx) = mpsc::channel();
    let db_file = paths.state_db_file.clone();
    let locker = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(&db_file).expect("open external conn");
        conn.execute_batch("BEGIN IMMEDIATE")
            .expect("begin external lock");
        let _ = lock_tx.send(());
        std::thread::sleep(Duration::from_millis(5_400));
        conn.execute_batch("COMMIT").expect("release external lock");
    });

    lock_rx.recv().expect("external lock acquired");

    let mut handles = Vec::with_capacity(ACTIVE_CHATS);
    for i in 0..ACTIVE_CHATS {
        let state = Arc::clone(&state);
        let p = i % PROJECT_COUNT;
        let pid = format!("P{p:04}");
        let sid = format!("G{:04}", p * SESSIONS_PER_PROJECT);
        handles.push(tokio::task::spawn_blocking(move || {
            let started = Instant::now();
            let routed = dispatch_agent_http_blocking(
                &state,
                "/api/ingestAgentHookEvent".to_string(),
                format!("bigdb-{pid}-{sid}"),
                hook_params(
                    &pid,
                    &sid,
                    "Stop",
                    "attention",
                    Some("2026-12-27T02:00:00.000Z"),
                ),
            );
            (
                pid,
                sid,
                routed.response.status(),
                started.elapsed().as_millis(),
            )
        }));
    }

    locker.join().expect("locker thread");

    let mut failed = 0usize;
    let mut settled = 0usize;
    let mut latencies_ms = Vec::with_capacity(ACTIVE_CHATS);
    for handle in handles {
        let (pid, sid, status, ms) = handle.await.expect("hook task");
        latencies_ms.push(ms);
        if status != StatusCode::OK {
            failed += 1;
        }
        if stored_activity(&state, &pid, &sid).as_deref() == Some("attention") {
            settled += 1;
        }
    }
    let (p50, p95, max) = latency_summary(latencies_ms);
    eprintln!(
        "[hook-ingest-bench] big-db ({} MiB, 600 sessions, 64 concurrent hooks, 5.4s lock): failed={failed}/{ACTIVE_CHATS} settled={settled}/{ACTIVE_CHATS} p50={p50}ms p95={p95}ms max={max}ms",
        db_bytes / (1024 * 1024)
    );

    assert_eq!(failed, 0, "no hook event may fail after a >5s lock spike");
    assert_eq!(settled, ACTIVE_CHATS);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn same_chat_hook_events_stay_ordered_and_never_double_count_on_retry() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());

    let project_id = "P1or0";
    let session_id = "G1or0";
    {
        let db = open_gxserver_database(&paths).expect("open db");
        insert_stand_in_project(&db, project_id, temp.path().to_str().unwrap());
        insert_stand_in_session(&db, project_id, session_id, "{}");
    }

    // Hold SQLite's write lock across 5.3s so attempt 1 hits SQLITE_BUSY and retries, while
    // UserPromptSubmit and Stop arrive in order for the SAME chat without explicit statusUpdatedAt.
    let (lock_tx, lock_rx) = mpsc::channel();
    let db_file = paths.state_db_file.clone();
    let locker = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(&db_file).expect("open external conn");
        conn.execute_batch("BEGIN IMMEDIATE")
            .expect("begin external lock");
        let _ = lock_tx.send(());
        std::thread::sleep(Duration::from_millis(5_300));
        conn.execute_batch("COMMIT").expect("release external lock");
    });

    lock_rx.recv().expect("external lock acquired");

    let state_1 = Arc::clone(&state);
    let t1 = tokio::task::spawn_blocking(move || {
        dispatch_agent_http_blocking(
            &state_1,
            "/api/ingestAgentHookEvent".to_string(),
            "order-prompt".to_string(),
            hook_params(project_id, session_id, "UserPromptSubmit", "working", None),
        )
        .response
        .status()
    });
    // Ensure UserPromptSubmit enters before Stop.
    tokio::time::sleep(Duration::from_millis(80)).await;
    let state_2 = Arc::clone(&state);
    let t2 = tokio::task::spawn_blocking(move || {
        dispatch_agent_http_blocking(
            &state_2,
            "/api/ingestAgentHookEvent".to_string(),
            "order-stop".to_string(),
            hook_params(project_id, session_id, "Stop", "attention", None),
        )
        .response
        .status()
    });

    locker.join().expect("locker thread");
    assert_eq!(t1.await.expect("t1"), StatusCode::OK);
    assert_eq!(t2.await.expect("t2"), StatusCode::OK);

    assert_eq!(
        stored_activity(&state, project_id, session_id).as_deref(),
        Some("attention"),
        "Stop must remain the final state; a retried UserPromptSubmit must never overwrite it"
    );

    // Verify notification_feed recorded at most one turn-end entry (never double-counted on retry).
    let db = open_gxserver_database(&paths).expect("open db");
    let feed_count: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM notification_feed WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![project_id, session_id],
            |row| row.get(0),
        )
        .expect("count notification_feed");
    assert!(
        feed_count <= 1,
        "retried hook event must never double-count notification_feed rows (got {feed_count})"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn read_only_hook_releases_fair_busy_turn_immediately() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());

    let project_id = "P1ro0";
    let session_id = "G1ro0";
    {
        let db = open_gxserver_database(&paths).expect("open db");
        insert_stand_in_project(&db, project_id, temp.path().to_str().unwrap());
        insert_stand_in_session(&db, project_id, session_id, "{}");
    }

    // Hold a short external lock so a no-op hook (`agent-hook-agent-mismatch`) actually takes
    // a fair_busy ticket before acquiring BEGIN IMMEDIATE and committing with zero DB writes
    // (where SQLite skips commit_hook).
    let (lock_tx, lock_rx) = mpsc::channel();
    let db_file = paths.state_db_file.clone();
    let locker = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(&db_file).expect("open external conn");
        conn.execute_batch("BEGIN IMMEDIATE")
            .expect("begin external lock");
        let _ = lock_tx.send(());
        std::thread::sleep(Duration::from_millis(60));
        conn.execute_batch("COMMIT").expect("release external lock");
    });

    lock_rx.recv().expect("external lock acquired");

    // Run a read-only no-op hook on a thread that keeps its db connection open briefly after
    // dispatch returns: if fair_busy was not released on transaction commit, the waiter below
    // would stall up to HOLDER_GONE (500ms) or connection drop (350ms).
    let state_ro = Arc::clone(&state);
    let (ro_tx, ro_rx) = mpsc::channel();
    let ro_thread = std::thread::spawn(move || {
        let prev = crate::storage::set_off_worker(true);
        let db = open_gxserver_database(&state_ro.paths).expect("open db");
        let repository = DomainRepository::new(&db, &state_ro.metadata.server_id);
        let mut params = Map::new();
        params.insert("projectId".to_string(), json!(project_id));
        params.insert("sessionId".to_string(), json!(session_id));
        params.insert("agentName".to_string(), json!("codex")); // mismatches session's `claude`
        params.insert("eventName".to_string(), json!("Stop"));
        let output = crate::agents::dispatch_agent_endpoint(
            &repository,
            &db,
            &state_ro.paths.home_dir,
            "/api/ingestAgentHookEvent",
            &params,
            None,
        )
        .expect("mismatch hook succeeds");
        assert_eq!(
            output.result.get("reason").and_then(Value::as_str),
            Some("agent-hook-agent-mismatch")
        );
        // Keep `db` alive while the second writer tests fair_busy wakeup latency.
        let _ = ro_tx.send(());
        std::thread::sleep(Duration::from_millis(350));
        drop(db);
        crate::storage::set_off_worker(prev);
    });

    locker.join().expect("locker thread");
    ro_rx.recv().expect("read-only hook finished");

    // Trigger a brief busy wait on a second off-worker thread; if the first thread still held its
    // fair_busy ticket, this thread would sit behind it until HOLDER_GONE (500ms) or drop (350ms).
    let (lock2_tx, lock2_rx) = mpsc::channel();
    let db_file2 = paths.state_db_file.clone();
    let locker2 = std::thread::spawn(move || {
        let conn = rusqlite::Connection::open(&db_file2).expect("open external conn 2");
        conn.execute_batch("BEGIN IMMEDIATE")
            .expect("begin external lock 2");
        let _ = lock2_tx.send(());
        std::thread::sleep(Duration::from_millis(20));
        conn.execute_batch("COMMIT")
            .expect("release external lock 2");
    });
    lock2_rx.recv().expect("external lock 2 acquired");

    let started = Instant::now();
    let prev = crate::storage::set_off_worker(true);
    let db2 = open_gxserver_database(&paths).expect("open db2");
    let tx2 = rusqlite::Transaction::new_unchecked(&db2, rusqlite::TransactionBehavior::Immediate)
        .expect("tx2 immediate");
    tx2.commit().expect("tx2 commit");
    drop(db2);
    crate::storage::set_off_worker(prev);
    let elapsed = started.elapsed();

    locker2.join().expect("locker2");
    ro_thread.join().expect("ro_thread");

    eprintln!(
        "[hook-ingest-bench] read-only-release-wakeup: elapsed={}ms",
        elapsed.as_millis()
    );
    assert!(
        elapsed < Duration::from_millis(250),
        "second writer waited {elapsed:?} behind a completed read-only hook transaction"
    );
}
