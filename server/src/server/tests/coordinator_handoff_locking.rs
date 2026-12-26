//! Lock-order and post-commit broadcast guarantees for coordinator handoffs (`/api/roleHandoff`)
//! and work imports (`run_coordinator_import`):
//! - `presentation_event_sequence` is always acquired before SQLite `BEGIN IMMEDIATE` (matching
//!   `presentation_write`), and `session_needs_you::write_lock()` before both, so concurrent
//!   handoffs and session writes cannot ABBA-deadlock or stall on `SQLITE_BUSY`.
//! - No `presentationDelta` (or post-commit side effect) is broadcast if the handoff transaction
//!   rolls back.

use super::*;
use crate::coordinators::{
    insert_coordinator, is_v1_silenced, list_work_items, now_iso, read_handoff, stamp_coordinator,
    write_work_item, CoordinatorVersion, WorkItem,
};
use crate::events::EventPayload;
use crate::security::SessionRole;
use crate::session_needs_you::{NeedsYouItem, NeedsYouRecord};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Barrier;

struct HandoffFixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
    source: String,
    bystander: String,
}

impl HandoffFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({ "name": "HandoffApp", "path": temp.path() })
                    .as_object()
                    .expect("params"),
            )
            .expect("project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let make_session = |title: &str| {
            repository
                .create_session(
                    json!({
                        "agentId": "claude",
                        "kind": "agent",
                        "projectId": project,
                        "title": title,
                    })
                    .as_object()
                    .expect("params"),
                    true,
                )
                .expect("session")["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string()
        };
        let source = make_session("Source Coordinator");
        let bystander = make_session("Bystander Session");
        insert_coordinator(&db, &project, &source, "Ship fast", "").expect("insert coordinator");
        stamp_coordinator(
            &db,
            &(project.clone(), source.clone()),
            CoordinatorVersion::V2,
        )
        .expect("stamp v2");
        Self {
            _temp: temp,
            state,
            project,
            source,
            bystander,
        }
    }

    fn seed_source_work(&self) {
        let db = crate::storage::open_gxserver_database(&self.state.paths).expect("db");
        let now = now_iso();
        let item = WorkItem {
            number: 1,
            title: "Open work item for handoff".to_string(),
            status: "now".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        write_work_item(&db, &(self.project.clone(), self.source.clone()), &item)
            .expect("write work item");
        let mut ny = NeedsYouRecord::default();
        ny.last = 1;
        ny.open.push(NeedsYouItem {
            tag: "Q1".to_string(),
            title: "Confirm handoff migration".to_string(),
            detail: "Pick an option".to_string(),
            command: String::new(),
            answers: vec!["Go".to_string()],
            recommended: "Go".to_string(),
            answer_details: Default::default(),
            opens_chat: Vec::new(),
            asked_at: now,
            notified: false,
            snoozed_until: None,
            kind: String::new(),
            holds: false,
            screen_target: None,
        });
        crate::session_needs_you::write_record(&db, &self.project, &self.source, &ny)
            .expect("write needs you");
    }

    async fn call_handoff(&self, token: &str, params: Value) -> (StatusCode, Value) {
        let request = rpc_request(
            "/api/roleHandoff",
            token,
            json!({ "protocolVersion": GXSERVER_PROTOCOL_VERSION, "params": params }),
        );
        let response = handle_http_request(self.state.clone(), request)
            .await
            .expect("response");
        let status = response.status();
        let body = response_json(response).await;
        (status, body)
    }

    fn drain_presentation_deltas(rx: &mut broadcast::Receiver<EventPayload>) -> Vec<Value> {
        let mut out = Vec::new();
        while let Ok(event) = rx.try_recv() {
            if event.get("type").and_then(Value::as_str) == Some("presentationDelta") {
                out.push((*event).clone());
            }
        }
        out
    }
}

/// Deterministically holds `presentation_event_sequence`, lets `handoff_call` start and attempt
/// its first lock, then acquires SQLite `BEGIN IMMEDIATE` (mirroring `presentation_write`) on a
/// separate connection with a short `busy_timeout`. Any path that takes `BEGIN IMMEDIATE` before
/// `presentation_event_sequence` ABBA-deadlocks here and fails with `SQLITE_BUSY`.
async fn assert_no_lock_inversion_against_presentation_write<Fut>(
    state: Arc<AppState>,
    project: String,
    bystander: String,
    handoff_call: Fut,
) -> (StatusCode, Value)
where
    Fut: std::future::Future<Output = (StatusCode, Value)> + Send + 'static,
{
    let seq_acquired = Arc::new(Barrier::new(2));
    let seq_acquired_bg = seq_acquired.clone();
    let state_bg = state.clone();

    let writer = tokio::task::spawn_blocking(move || {
        let _seq = crate::server::presentation_delta::lock_presentation_event_sequence(&state_bg)
            .expect("lock presentation_event_sequence");
        seq_acquired_bg.wait();
        // Give the concurrent handoff task time to enter its blocking DB closure and attempt its
        // first lock acquisition. With the fixed lock order it waits on
        // `presentation_event_sequence` before touching SQLite; with inverted lock order it would
        // already hold SQLite `BEGIN IMMEDIATE` and deadlock the transaction below.
        std::thread::sleep(Duration::from_millis(80));
        let db = crate::storage::open_gxserver_database_with_busy_timeout(
            &state_bg.paths,
            Duration::from_millis(250),
        )
        .expect("open db with short busy timeout");
        let tx = rusqlite::Transaction::new_unchecked(
            &db,
            rusqlite::TransactionBehavior::Immediate,
        )
        .expect(
            "BEGIN IMMEDIATE while holding presentation_event_sequence must not stall on handoff",
        );
        let repository = DomainRepository::new(&tx, state_bg.metadata.server_id.as_str());
        let mut upd = Map::new();
        upd.insert("projectId".to_string(), json!(project));
        upd.insert("sessionId".to_string(), json!(bystander));
        upd.insert("title".to_string(), json!("Updated during handoff"));
        repository.update_session(&upd).expect("update bystander");
        let revision =
            crate::presentation::increment_presentation_revision(&tx).expect("increment revision");
        tx.commit().expect("commit bystander update");
        revision
    });

    // Wait until the background writer holds `presentation_event_sequence` before starting handoff.
    tokio::task::spawn_blocking(move || seq_acquired.wait())
        .await
        .expect("barrier");

    let (handoff_res, writer_res) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(handoff_call, writer)
    })
    .await
    .expect("concurrent handoff and presentation_write must not deadlock or stall");

    let _revision = writer_res.expect("writer task");
    handoff_res
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handoff_prepare_transfer_and_commit_match_presentation_write_lock_order() {
    let fixture = HandoffFixture::new();
    fixture.seed_source_work();
    let owner_token = fixture.state.auth_token.clone();
    let mut events_rx = fixture.state.event_hub.subscribe();

    // 1. Deterministic ABBA check on `prepare` (auto-creating a v2 successor session).
    let (status, prepared) = assert_no_lock_inversion_against_presentation_write(
        fixture.state.clone(),
        fixture.project.clone(),
        fixture.bystander.clone(),
        {
            let state = fixture.state.clone();
            let token = owner_token.clone();
            let project = fixture.project.clone();
            let source = fixture.source.clone();
            async move {
                let req = rpc_request(
                    "/api/roleHandoff",
                    &token,
                    json!({
                        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                        "params": {
                            "op": "prepare",
                            "fromProjectId": project,
                            "fromSessionId": source,
                            "title": "Successor Coordinator",
                        }
                    }),
                );
                let resp = handle_http_request(state, req).await.expect("prepare");
                let st = resp.status();
                let body = response_json(resp).await;
                (st, body)
            }
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    let handoff_id = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();
    let target_session_id = prepared["result"]["target"]["sessionId"]
        .as_str()
        .expect("target sessionId")
        .to_string();

    // 2. Deterministic ABBA check on `transfer` (moves work item + needs-you + summary Live page).
    let (status, transferred) = assert_no_lock_inversion_against_presentation_write(
        fixture.state.clone(),
        fixture.project.clone(),
        fixture.bystander.clone(),
        {
            let state = fixture.state.clone();
            let token = owner_token.clone();
            let hid = handoff_id.clone();
            async move {
                let req = rpc_request(
                    "/api/roleHandoff",
                    &token,
                    json!({
                        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                        "params": {
                            "op": "transfer",
                            "handoffId": hid,
                        }
                    }),
                );
                let resp = handle_http_request(state, req).await.expect("transfer");
                let st = resp.status();
                let body = response_json(resp).await;
                (st, body)
            }
        },
    )
    .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    assert_eq!(transferred["result"]["state"], "transferred");
    assert!(
        transferred["result"]["import"]["summaryPage"]["id"]
            .as_str()
            .is_some(),
        "post-commit summary page should still be published: {transferred}"
    );

    // 3. Acknowledge from the prepared successor coordinator.
    let target_token = fixture.state.security.session_tokens.mint_session(
        &fixture.project,
        &target_session_id,
        SessionRole::Coordinator,
    );
    let (status, acked) = fixture
        .call_handoff(
            &target_token,
            json!({ "op": "ack", "handoffId": handoff_id }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "ack failed: {acked}");
    assert_eq!(acked["result"]["state"], "acknowledged");

    // 4. Deterministic ABBA check on `commit` alongside continuous concurrent `presentation_write`
    //    session updates to prove strictly ordered, stall-free completion.
    let stop_stress = Arc::new(AtomicBool::new(false));
    let stress_handle = {
        let state = fixture.state.clone();
        let project = fixture.project.clone();
        let bystander = fixture.bystander.clone();
        let stop = stop_stress.clone();
        tokio::task::spawn_blocking(move || {
            let db = crate::storage::open_gxserver_database(&state.paths).expect("stress db");
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let mut count = 0usize;
            while !stop.load(Ordering::Acquire) && count < 40 {
                count += 1;
                crate::server::presentation_write(&state, &db, |events| {
                    let mut upd = Map::new();
                    upd.insert("projectId".to_string(), json!(project));
                    upd.insert("sessionId".to_string(), json!(bystander));
                    upd.insert("title".to_string(), json!(format!("Stress {count}")));
                    repository.update_session(&upd)?;
                    crate::server::queue_session_change(events, &repository, &project, &bystander)?;
                    Ok(())
                })
                .expect("concurrent presentation_write must not fail with SQLITE_BUSY");
            }
            count
        })
    };

    let (status, committed) = assert_no_lock_inversion_against_presentation_write(
        fixture.state.clone(),
        fixture.project.clone(),
        fixture.bystander.clone(),
        {
            let state = fixture.state.clone();
            let token = owner_token.clone();
            let hid = handoff_id.clone();
            async move {
                let req = rpc_request(
                    "/api/roleHandoff",
                    &token,
                    json!({
                        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                        "params": {
                            "op": "commit",
                            "handoffId": hid,
                        }
                    }),
                );
                let resp = handle_http_request(state, req).await.expect("commit");
                let st = resp.status();
                let body = response_json(resp).await;
                (st, body)
            }
        },
    )
    .await;
    stop_stress.store(true, Ordering::Release);
    let stress_writes = stress_handle.await.expect("stress task");
    assert!(
        stress_writes > 0,
        "expected concurrent presentation_write activity"
    );
    assert_eq!(status, StatusCode::OK, "commit failed: {committed}");
    assert_eq!(committed["result"]["state"], "committed");

    // Verify all broadcast presentation deltas arrived strictly in increasing revision order.
    let deltas = HandoffFixture::drain_presentation_deltas(&mut events_rx);
    assert!(
        deltas.len() >= 3,
        "expected presentation deltas from prepare, transfer, and commit"
    );
    let revisions: Vec<i64> = deltas
        .iter()
        .map(|d| d["revision"].as_i64().expect("numeric revision"))
        .collect();
    for pair in revisions.windows(2) {
        assert!(
            pair[1] > pair[0],
            "presentation delta broadcast order must match revision order: {revisions:?}"
        );
    }

    // Verify committed state persisted cleanly.
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    assert!(
        is_v1_silenced(&db, &(fixture.project.clone(), fixture.source.clone())),
        "source coordinator should be silenced after commit"
    );
    let dest_items =
        list_work_items(&db, &(fixture.project.clone(), target_session_id)).expect("dest items");
    assert_eq!(dest_items.len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handoff_transfer_matches_needs_you_write_lock_order() {
    let fixture = HandoffFixture::new();
    fixture.seed_source_work();

    let (status, prepared) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "title": "NeedsYou Lock Order Target",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    let handoff_id = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();

    // Deterministically mirror `session_needs_you::api`: hold `write_lock()` first, let
    // `transfer` start, then acquire `presentation_event_sequence` and write to SQLite with a
    // short busy timeout. If `transfer` acquired `BEGIN IMMEDIATE` or `presentation_event_sequence`
    // before `write_lock()`, this ABBA-deadlocks and fails with `SQLITE_BUSY`.
    let lock_acquired = Arc::new(Barrier::new(2));
    let lock_acquired_bg = lock_acquired.clone();
    let state_bg = fixture.state.clone();
    let project_bg = fixture.project.clone();
    let bystander_bg = fixture.bystander.clone();

    let ny_writer = tokio::task::spawn_blocking(move || {
        let _ny_lock = crate::session_needs_you::write_lock();
        lock_acquired_bg.wait();
        std::thread::sleep(Duration::from_millis(80));
        let db = crate::storage::open_gxserver_database_with_busy_timeout(
            &state_bg.paths,
            Duration::from_millis(250),
        )
        .expect("open db with short busy timeout");
        let repository = DomainRepository::new(&db, state_bg.metadata.server_id.as_str());
        crate::server::presentation_delta::schedule_presentation_session_delta(
            &state_bg,
            &db,
            &repository,
            &project_bg,
            &bystander_bg,
        )
        .expect("schedule_presentation_session_delta under needs_you write_lock must not stall");
    });

    tokio::task::spawn_blocking(move || lock_acquired.wait())
        .await
        .expect("barrier");

    let (transfer_res, ny_res) = tokio::time::timeout(Duration::from_secs(10), async {
        tokio::join!(
            fixture.call_handoff(
                &fixture.state.auth_token,
                json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
            ),
            ny_writer
        )
    })
    .await
    .expect("concurrent transfer and session_needs_you write_lock must not deadlock");

    ny_res.expect("ny_writer task");
    let (status, transferred) = transfer_res;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    assert_eq!(transferred["result"]["state"], "transferred");
}

#[tokio::test(flavor = "multi_thread")]
async fn handoff_prepare_does_not_announce_when_transaction_rolls_back() {
    let fixture = HandoffFixture::new();
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let rev_before = crate::presentation::read_presentation_revision(&db).expect("rev before");
    let sessions_before = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str())
        .list_sessions(Some(&fixture.project))
        .expect("sessions before")
        .len();
    // Force `write_handoff` to fail AFTER `create_final_v2_successor` has created the session and
    // queued its delta inside the transaction.
    db.execute_batch(
        "CREATE TRIGGER fail_handoff_insert BEFORE INSERT ON role_handoffs \
         BEGIN SELECT RAISE(ABORT, 'simulated prepare rollback'); END;",
    )
    .expect("install trigger");
    drop(db);

    let mut events_rx = fixture.state.event_hub.subscribe();
    let (status, body) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "title": "Should Roll Back",
            }),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "expected rollback failure: {body}");

    let deltas = HandoffFixture::drain_presentation_deltas(&mut events_rx);
    assert!(
        deltas.is_empty(),
        "failed prepare must not announce an uncommitted successor: {deltas:?}"
    );

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    assert_eq!(
        crate::presentation::read_presentation_revision(&db).expect("rev after"),
        rev_before,
        "presentation revision must not advance on rollback"
    );
    let sessions_after = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str())
        .list_sessions(Some(&fixture.project))
        .expect("sessions after")
        .len();
    assert_eq!(
        sessions_after, sessions_before,
        "rolled-back successor session must not remain in SQLite"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn handoff_transfer_and_commit_do_not_announce_when_transaction_rolls_back() {
    let fixture = HandoffFixture::new();
    fixture.seed_source_work();

    // Prepare a real successor first (without any failing trigger).
    let (status, prepared) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "title": "Rollback Target",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    let handoff_id = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();
    let target_session_id = prepared["result"]["target"]["sessionId"]
        .as_str()
        .expect("target sessionId")
        .to_string();

    // --- Subtest A: `transfer` rolls back right at revision reservation before commit ---
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let rev_before = crate::presentation::read_presentation_revision(&db).expect("rev before");
        db.execute_batch(
            "CREATE TRIGGER fail_rev_insert BEFORE INSERT ON metadata \
             WHEN NEW.key = 'presentationRevision' \
             BEGIN SELECT RAISE(ABORT, 'simulated transfer rollback'); END; \
             CREATE TRIGGER fail_rev_update BEFORE UPDATE ON metadata \
             WHEN NEW.key = 'presentationRevision' \
             BEGIN SELECT RAISE(ABORT, 'simulated transfer rollback'); END;",
        )
        .expect("install rev trigger");
        drop(db);

        let mut events_rx = fixture.state.event_hub.subscribe();
        let (status, body) = fixture
            .call_handoff(
                &fixture.state.auth_token,
                json!({ "op": "transfer", "handoffId": handoff_id }),
            )
            .await;
        assert_ne!(
            status,
            StatusCode::OK,
            "expected transfer rollback failure: {body}"
        );

        let deltas = HandoffFixture::drain_presentation_deltas(&mut events_rx);
        assert!(
            deltas.is_empty(),
            "failed transfer must not broadcast presentation deltas: {deltas:?}"
        );

        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        assert_eq!(
            crate::presentation::read_presentation_revision(&db).expect("rev after"),
            rev_before
        );
        let rec = read_handoff(&db, &handoff_id)
            .expect("read handoff")
            .expect("handoff row");
        assert_eq!(rec.state, "preparing", "transfer state must roll back");
        assert_eq!(
            list_work_items(&db, &(fixture.project.clone(), fixture.source.clone()))
                .expect("source items")
                .len(),
            1,
            "source work item must remain intact after rolled-back transfer"
        );
        assert!(
            list_work_items(&db, &(fixture.project.clone(), target_session_id.clone()))
                .expect("target items")
                .is_empty(),
            "target must have no moved items after rolled-back transfer"
        );
        db.execute_batch("DROP TRIGGER fail_rev_insert; DROP TRIGGER fail_rev_update;")
            .expect("drop rev trigger");
    }

    // Complete transfer + ack cleanly so we can test `commit` rollback.
    let (status, transferred) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    let target_token = fixture.state.security.session_tokens.mint_session(
        &fixture.project,
        &target_session_id,
        SessionRole::Coordinator,
    );
    let (status, acked) = fixture
        .call_handoff(
            &target_token,
            json!({ "op": "ack", "handoffId": handoff_id }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "ack failed: {acked}");

    // --- Subtest B: `commit` rolls back right at revision reservation before commit ---
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let rev_before = crate::presentation::read_presentation_revision(&db).expect("rev before");
        db.execute_batch(
            "CREATE TRIGGER fail_rev_commit_insert BEFORE INSERT ON metadata \
             WHEN NEW.key = 'presentationRevision' \
             BEGIN SELECT RAISE(ABORT, 'simulated commit rollback'); END; \
             CREATE TRIGGER fail_rev_commit BEFORE UPDATE ON metadata \
             WHEN NEW.key = 'presentationRevision' \
             BEGIN SELECT RAISE(ABORT, 'simulated commit rollback'); END;",
        )
        .expect("install commit rev trigger");
        drop(db);

        let mut events_rx = fixture.state.event_hub.subscribe();
        let (status, body) = fixture
            .call_handoff(
                &fixture.state.auth_token,
                json!({ "op": "commit", "handoffId": handoff_id }),
            )
            .await;
        assert_ne!(
            status,
            StatusCode::OK,
            "expected commit rollback failure: {body}"
        );

        let deltas = HandoffFixture::drain_presentation_deltas(&mut events_rx);
        assert!(
            deltas.is_empty(),
            "failed commit must not broadcast presentation deltas: {deltas:?}"
        );

        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        assert_eq!(
            crate::presentation::read_presentation_revision(&db).expect("rev after"),
            rev_before
        );
        let rec = read_handoff(&db, &handoff_id)
            .expect("read handoff")
            .expect("handoff row");
        assert_eq!(rec.state, "acknowledged", "commit state must roll back");
        assert!(
            !is_v1_silenced(&db, &(fixture.project.clone(), fixture.source.clone())),
            "source coordinator must not be silenced after rolled-back commit"
        );
    }
}
