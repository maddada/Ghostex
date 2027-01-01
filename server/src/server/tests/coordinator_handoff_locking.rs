//! Lock-order and post-commit broadcast guarantees for coordinator handoffs (`/api/roleHandoff`)
//! and work imports (`run_coordinator_import`):
//! - `presentation_event_sequence` is always acquired before SQLite `BEGIN IMMEDIATE` (matching
//!   `presentation_write`), and `session_needs_you::write_lock()` before both, so concurrent
//!   handoffs and session writes cannot ABBA-deadlock or stall on `SQLITE_BUSY`.
//! - No `presentationDelta` (or post-commit side effect) is broadcast if the handoff transaction
//!   rolls back.

use super::*;
use crate::coordinators::{
    find_imported_item, handoff_item_fingerprint, insert_coordinator,
    is_summary_reservation_in_flight, is_v1_silenced, list_work_items, now_iso, read_handoff,
    record_imported_item, run_coordinator_import, run_coordinator_import_in_transaction,
    stamp_coordinator, write_work_item, CoordinatorVersion, ImportOptions, WorkItem,
};
use crate::events::EventPayload;
use crate::ids::create_global_session_ref;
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
            from_autopilot: false,
            screen_target: None,
            merge: None,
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

impl HandoffFixture {
    fn create_v2_coordinator(&self, title: &str) -> String {
        let db = crate::storage::open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let id = repository
            .create_session(
                json!({
                    "agentId": "claude",
                    "kind": "agent",
                    "projectId": self.project,
                    "title": title,
                })
                .as_object()
                .expect("params"),
                true,
            )
            .expect("session")["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        insert_coordinator(&db, &self.project, &id, "", "").expect("insert coordinator");
        stamp_coordinator(
            &db,
            &(self.project.clone(), id.clone()),
            CoordinatorVersion::V2,
        )
        .expect("stamp v2");
        id
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn import_post_commit_drop_releases_in_flight_summary_reservation() {
    let opts = ImportOptions {
        no_note: true,
        ..ImportOptions::default()
    };

    // Hold a second independent import between `apply_under_needs_you_lock` and
    // `apply_after_commit` (with `needs_you_lock` already released, mirroring a parallel test
    // publishing its summary page) so we prove per-reservation isolation deterministically.
    let other_fixture = HandoffFixture::new();
    other_fixture.seed_source_work();
    let other_dest = other_fixture.create_v2_coordinator("Concurrent In-Flight Target");
    let other_source_key = (other_fixture.project.clone(), other_fixture.source.clone());
    let other_dest_key = (other_fixture.project.clone(), other_dest.clone());
    let other_server_id = other_fixture.state.metadata.server_id.as_str();
    let other_summary_fp = handoff_item_fingerprint(&[
        "summary_page",
        &create_global_session_ref(other_server_id, &other_source_key.0, &other_source_key.1),
        &create_global_session_ref(other_server_id, &other_dest_key.0, &other_dest_key.1),
    ]);
    let other_db = crate::storage::open_gxserver_database(&other_fixture.state.paths).expect("db");
    let other_repository = DomainRepository::new(&other_db, other_server_id);
    let (other_reservation, other_post_commit) = {
        let needs_you_lock = crate::session_needs_you::write_lock();
        let (mut result, _, _, mut post_commit) =
            crate::server::presentation_write(&other_fixture.state, &other_db, |events| {
                run_coordinator_import_in_transaction(
                    &other_fixture.state,
                    &other_db,
                    &other_repository,
                    &other_source_key,
                    &other_dest_key,
                    &opts,
                    Some(events),
                    Some(&needs_you_lock),
                )
            })
            .expect("other in-transaction import");
        let reservation = find_imported_item(
            &other_db,
            &other_source_key,
            &other_dest_key,
            "summary_page",
            &other_summary_fp,
        )
        .expect("other pending summary reservation");
        post_commit.apply_under_needs_you_lock(&other_fixture.state, &other_db, Some(&mut result));
        (reservation, post_commit)
    };
    assert!(
        is_summary_reservation_in_flight(&other_reservation),
        "concurrent import guard must hold its own in-flight reservation"
    );

    let fixture = HandoffFixture::new();
    fixture.seed_source_work();
    let dest = fixture.create_v2_coordinator("Guard Drop Target");
    let source_key = (fixture.project.clone(), fixture.source.clone());
    let dest_key = (fixture.project.clone(), dest.clone());
    let server_id = fixture.state.metadata.server_id.as_str();
    let summary_fp = handoff_item_fingerprint(&[
        "summary_page",
        &create_global_session_ref(server_id, &source_key.0, &source_key.1),
        &create_global_session_ref(server_id, &dest_key.0, &dest_key.1),
    ]);

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repository = DomainRepository::new(&db, server_id);

    let reservation = {
        let needs_you_lock = crate::session_needs_you::write_lock();
        let (mut result, _, _, mut post_commit) =
            crate::server::presentation_write(&fixture.state, &db, |events| {
                run_coordinator_import_in_transaction(
                    &fixture.state,
                    &db,
                    &repository,
                    &source_key,
                    &dest_key,
                    &opts,
                    Some(events),
                    Some(&needs_you_lock),
                )
            })
            .expect("in-transaction import");
        let reservation =
            find_imported_item(&db, &source_key, &dest_key, "summary_page", &summary_fp)
                .expect("pending summary reservation must be persisted");
        assert!(
            reservation.starts_with("pending:"),
            "expected pending reservation, got {reservation}"
        );
        assert_ne!(reservation, other_reservation);
        assert!(
            !is_summary_reservation_in_flight(&reservation),
            "reservation must not be marked in-flight before apply_under_needs_you_lock"
        );
        post_commit.apply_under_needs_you_lock(&fixture.state, &db, Some(&mut result));
        assert!(
            is_summary_reservation_in_flight(&reservation),
            "guard must hold this import's in-flight reservation after apply_under_needs_you_lock"
        );
        // Drop `post_commit` early without calling `apply_after_commit` (simulates panic/unwind).
        drop(post_commit);
        reservation
    };
    assert!(
        !is_summary_reservation_in_flight(&reservation),
        "dropping ImportPostCommit early must release this import's in-flight summary reservation"
    );
    assert!(
        is_summary_reservation_in_flight(&other_reservation),
        "dropping this import's guard must not release another concurrent import's reservation"
    );

    // Retry with `total_moved == 0` must still publish the real non-empty saved summary page.
    let (retry_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &source_key,
        &dest_key,
        &opts,
    )
    .expect("retry import after early drop");
    let page_id = retry_result["summaryPage"]["id"]
        .as_str()
        .expect("retry should publish saved summary page");
    let stored = crate::visual_pages::stored_page(&fixture.state.paths.root_dir, page_id)
        .expect("stored summary page");
    assert!(
        stored.html.contains("Open work item for handoff"),
        "recovered summary page must contain real moved work, not a blank summary"
    );

    drop(other_post_commit);
    assert!(
        !is_summary_reservation_in_flight(&other_reservation),
        "dropping the concurrent ImportPostCommit must release its own reservation"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn summary_page_retries_with_real_content_after_publish_failure_and_reconciles_without_duplicates(
) {
    let fixture = HandoffFixture::new();
    fixture.seed_source_work();
    let dest = fixture.create_v2_coordinator("Summary Retry Target");
    let source_key = (fixture.project.clone(), fixture.source.clone());
    let dest_key = (fixture.project.clone(), dest.clone());
    let server_id = fixture.state.metadata.server_id.as_str();
    let source_ref = create_global_session_ref(server_id, &source_key.0, &source_key.1);
    let dest_ref = create_global_session_ref(server_id, &dest_key.0, &dest_key.1);
    let summary_fp = handoff_item_fingerprint(&["summary_page", &source_ref, &dest_ref]);
    let opts = ImportOptions {
        no_note: true,
        ..ImportOptions::default()
    };

    // Obstruct `visual-pages` with a regular file so `publish_page` fails cleanly on Run 1.
    let pages_dir = fixture.state.paths.root_dir.join("visual-pages");
    std::fs::write(&pages_dir, b"not-a-directory").expect("obstruct visual-pages");

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repository = DomainRepository::new(&db, server_id);
    let (first_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &source_key,
        &dest_key,
        &opts,
    )
    .expect("first import commits work even when summary publish fails");
    assert!(
        first_result["summaryPage"].is_null(),
        "failed publish should leave summaryPage unset: {first_result}"
    );
    assert!(
        first_result["warnings"]
            .as_array()
            .is_some_and(|w| !w.is_empty()),
        "failed publish should emit warning: {first_result}"
    );
    let reserved = find_imported_item(&db, &source_key, &dest_key, "summary_page", &summary_fp)
        .expect("pending reservation must remain durable for retry");
    assert!(
        reserved.starts_with("pending:"),
        "expected pending reservation, got {reserved}"
    );

    // Clear obstruction and retry (`total_moved == 0` because work already moved).
    std::fs::remove_file(&pages_dir).expect("remove obstruction");
    let (retry_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &source_key,
        &dest_key,
        &opts,
    )
    .expect("retry import publishes saved summary page");
    assert_eq!(retry_result["counts"]["totalMoved"], 0);
    let page_id = retry_result["summaryPage"]["id"]
        .as_str()
        .expect("retry should publish summary page")
        .to_string();
    let stored = crate::visual_pages::stored_page(&fixture.state.paths.root_dir, &page_id)
        .expect("stored summary page");
    assert!(
        stored.html.contains("Open work item for handoff"),
        "retried summary page must preserve real moved work instead of rendering a blank page"
    );
    assert_eq!(
        find_imported_item(&db, &source_key, &dest_key, "summary_page", &summary_fp).as_deref(),
        Some(page_id.as_str())
    );

    // Simulate a crash or DB write error AFTER `publish_page` succeeded and BEFORE
    // `record_imported_item` saved `page_id`: retry must adopt `page_id` with zero duplicate files.
    record_imported_item(
        &db,
        &source_key,
        &dest_key,
        "summary_page",
        &summary_fp,
        "pending:simulated-crash-after-publish",
        None,
    )
    .expect("simulate crash after publish");
    let html_count_before = std::fs::read_dir(&pages_dir)
        .expect("read visual-pages")
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("html"))
        .count();

    let (reconciled, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &source_key,
        &dest_key,
        &opts,
    )
    .expect("reconcile import");
    assert_eq!(reconciled["summaryPage"]["id"], page_id);
    assert_eq!(reconciled["summaryPage"]["reused"], true);
    let html_count_after = std::fs::read_dir(&pages_dir)
        .expect("read visual-pages")
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("html"))
        .count();
    assert_eq!(
        html_count_after, html_count_before,
        "reconciliation must not publish a duplicate summary Live page"
    );
    assert_eq!(
        find_imported_item(&db, &source_key, &dest_key, "summary_page", &summary_fp).as_deref(),
        Some(page_id.as_str())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn page_file_moves_rollback_cleanly_keep_linked_sections_atomic_and_chain_imports() {
    let fixture = HandoffFixture::new();
    let coord_b = fixture.create_v2_coordinator("Coordinator B");
    let coord_c = fixture.create_v2_coordinator("Coordinator C");
    let server_id = fixture.state.metadata.server_id.as_str();
    let source_ref = create_global_session_ref(server_id, &fixture.project, &fixture.source);
    let ref_b = create_global_session_ref(server_id, &fixture.project, &coord_b);
    let ref_c = create_global_session_ref(server_id, &fixture.project, &coord_c);

    // Publish an active cover page and a cover-linked `awaitsSeen` section on `source`.
    let cover_html = "<!doctype html><html><body><h1>Cover</h1>\
        <gx-question tag=\"Q1\" title=\"Proceed?\"><gx-choice value=\"Yes\"></gx-choice></gx-question>\
        </body></html>";
    let cover_prepared =
        crate::visual_pages::prepare_page(cover_html, std::path::Path::new("/")).expect("prep");
    let cover_id = crate::visual_pages::publish_page(
        &fixture.state,
        "Cover Plan",
        &cover_prepared.html,
        Some(&source_ref),
        None,
        false,
    )
    .expect("publish cover");

    let section_html = "<!doctype html><html><body><h1>Section</h1><p>Details</p></body></html>";
    let section_prepared =
        crate::visual_pages::prepare_page(section_html, std::path::Path::new("/")).expect("prep");
    let linked_id = crate::visual_pages::publish_system_page(
        &fixture.state,
        "Linked Section",
        &section_prepared.html,
        Some(&source_ref),
        &[("linkedFrom", json!(cover_id)), ("awaitsSeen", json!(true))],
    )
    .expect("publish linked section");
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        assert!(crate::session_chat_open_questions::note_linked_page_on_db(
            &fixture.state,
            &db,
            &fixture.project,
            &fixture.source,
            &linked_id,
            true,
        ));
    }

    // Prepare handoff from `source` -> `coord_b`.
    let (status, prepared) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "toProjectId": fixture.project,
                "toSessionId": coord_b,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    let handoff_id = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();

    // 1. Force rollback right before commit: neither disk files nor `coord_b` linked lists may change.
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        db.execute_batch(
            "CREATE TRIGGER fail_page_tx_rev BEFORE UPDATE ON metadata \
             WHEN NEW.key = 'presentationRevision' \
             BEGIN SELECT RAISE(ABORT, 'simulated page transfer rollback'); END;",
        )
        .expect("install trigger");
    }
    let (status, _) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
        )
        .await;
    assert_ne!(status, StatusCode::OK);
    let cover_after_rb =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &cover_id)
            .expect("cover record");
    let linked_after_rb =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &linked_id)
            .expect("linked record");
    assert_eq!(
        cover_after_rb.session_ref, source_ref,
        "rollback must not repoint cover page on disk"
    );
    assert_eq!(
        linked_after_rb.session_ref, source_ref,
        "rollback must not repoint linked section on disk"
    );
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        assert!(
            crate::session_chat_open_questions::read_linked_page_ids(
                &db,
                &fixture.project,
                &coord_b
            )
            .is_empty(),
            "rollback must roll back note_linked_page_on_db atomically"
        );
        assert!(
            crate::session_chat_open_questions::read_removed_page_ids(
                &db,
                &fixture.project,
                &fixture.source
            )
            .is_empty(),
            "rollback must leave source page unremoved"
        );
        db.execute_batch("DROP TRIGGER fail_page_tx_rev;")
            .expect("drop trigger");
    }

    // 2. Commit A -> B transfer, then immediately chain B -> C import: both cover and linked
    //    section must carry forward all the way to C with updated `sessionRef` and DB lists.
    let (status, transferred) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    let cover_on_b =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &cover_id)
            .expect("cover on B");
    let linked_on_b =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &linked_id)
            .expect("linked on B");
    assert_eq!(cover_on_b.session_ref, ref_b);
    assert_eq!(linked_on_b.session_ref, ref_b);
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        assert!(
            crate::session_chat_open_questions::read_linked_page_ids(
                &db,
                &fixture.project,
                &coord_b
            )
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&linked_id)),
            "linked section must be registered on coord_b"
        );
        let repository = DomainRepository::new(&db, server_id);
        let opts = ImportOptions {
            no_page: true,
            no_note: true,
            ..ImportOptions::default()
        };
        let (chained, _, _) = run_coordinator_import(
            &fixture.state,
            &db,
            &repository,
            &(fixture.project.clone(), coord_b.clone()),
            &(fixture.project.clone(), coord_c.clone()),
            &opts,
        )
        .expect("chained B -> C import");
        assert_eq!(chained["counts"]["pages"], 1);
    }
    let cover_on_c =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &cover_id)
            .expect("cover on C");
    let linked_on_c =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &linked_id)
            .expect("linked on C");
    assert_eq!(cover_on_c.session_ref, ref_c);
    assert_eq!(linked_on_c.session_ref, ref_c);
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    assert!(
        crate::session_chat_open_questions::read_linked_page_ids(&db, &fixture.project, &coord_c)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&linked_id)),
        "linked section must chain cleanly to coord_c"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn failed_repoint_page_session_compensates_db_and_never_strands_page() {
    let fixture = HandoffFixture::new();
    let dest = fixture.create_v2_coordinator("Repoint Failure Target");
    let server_id = fixture.state.metadata.server_id.as_str();
    let source_ref = create_global_session_ref(server_id, &fixture.project, &fixture.source);
    let dest_ref = create_global_session_ref(server_id, &fixture.project, &dest);

    let html = "<!doctype html><html><body><h1>Page</h1>\
        <gx-question tag=\"Q1\" title=\"Check?\"><gx-choice value=\"OK\"></gx-choice></gx-question>\
        </body></html>";
    let prepared =
        crate::visual_pages::prepare_page(html, std::path::Path::new("/")).expect("prep");
    let page_id = crate::visual_pages::publish_page(
        &fixture.state,
        "Keep Visible",
        &prepared.html,
        Some(&source_ref),
        None,
        false,
    )
    .expect("publish page");

    // Also attach a cover-linked `awaitsSeen` section (which has `entry.title == None`) and block
    // its repoint too so we prove linked-section repoint failures emit warnings and never strand.
    let section_prepared = crate::visual_pages::prepare_page(
        "<!doctype html><html><body><h1>Linked</h1></body></html>",
        std::path::Path::new("/"),
    )
    .expect("prep section");
    let linked_id = crate::visual_pages::publish_system_page(
        &fixture.state,
        "Linked Keep Visible",
        &section_prepared.html,
        Some(&source_ref),
        &[("linkedFrom", json!(page_id)), ("awaitsSeen", json!(true))],
    )
    .expect("publish linked");
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        crate::session_chat_open_questions::note_linked_page_on_db(
            &fixture.state,
            &db,
            &fixture.project,
            &fixture.source,
            &linked_id,
            true,
        );
    }

    // Force `visual_pages::store::write_record` to fail with EISDIR by placing directories at
    // `<page_id>.json.tmp` and `<linked_id>.json.tmp` (works cross-platform, even as root).
    let tmp_blocker = fixture
        .state
        .paths
        .root_dir
        .join("visual-pages")
        .join(format!("{page_id}.json.tmp"));
    let linked_tmp_blocker = fixture
        .state
        .paths
        .root_dir
        .join("visual-pages")
        .join(format!("{linked_id}.json.tmp"));
    std::fs::create_dir(&tmp_blocker).expect("block json.tmp");
    std::fs::create_dir(&linked_tmp_blocker).expect("block linked json.tmp");

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repository = DomainRepository::new(&db, server_id);
    let opts = ImportOptions {
        no_page: true,
        no_note: true,
        ..ImportOptions::default()
    };
    let (failed_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &(fixture.project.clone(), fixture.source.clone()),
        &(fixture.project.clone(), dest.clone()),
        &opts,
    )
    .expect("import succeeds with warning when repoint fails");

    let warnings = failed_result["warnings"]
        .as_array()
        .expect("warnings array");
    assert!(
        warnings.iter().any(|v| v
            .as_str()
            .is_some_and(|s| s.contains(&page_id) && s.contains("Could not repoint page"))),
        "cover page repoint failure must record a warning: {failed_result}"
    );
    assert!(
        warnings.iter().any(|v| v
            .as_str()
            .is_some_and(|s| s.contains(&linked_id) && s.contains("Could not repoint page"))),
        "linked section repoint failure must also record a warning (never silently dropped): {failed_result}"
    );
    let on_disk =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &page_id)
            .expect("page on disk");
    assert_eq!(on_disk.session_ref, source_ref);
    let linked_on_disk =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &linked_id)
            .expect("linked on disk");
    assert_eq!(linked_on_disk.session_ref, source_ref);
    assert!(
        crate::session_chat_open_questions::read_published_page_ids(
            &db,
            &fixture.project,
            &fixture.source
        )
        .iter()
        .any(|id| id.eq_ignore_ascii_case(&page_id)),
        "failed repoint must restore page onto source so it is never stranded"
    );
    assert!(
        !crate::session_chat_open_questions::read_removed_page_ids(
            &db,
            &fixture.project,
            &fixture.source
        )
        .iter()
        .any(|id| id.eq_ignore_ascii_case(&page_id) || id.eq_ignore_ascii_case(&linked_id)),
        "failed repoint must clear source REMOVED_KEY entries"
    );
    assert!(
        !crate::session_chat_open_questions::read_published_page_ids(&db, &fixture.project, &dest)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&page_id)),
        "failed repoint must remove page from dest PUBLISHED_KEY"
    );
    assert!(
        !crate::session_chat_open_questions::read_linked_page_ids(&db, &fixture.project, &dest)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&linked_id)),
        "failed repoint must remove linked section from dest LINKED_KEY"
    );

    // Clear the transient I/O failure and retry: both pages must now move cleanly onto `dest`.
    std::fs::remove_dir(&tmp_blocker).expect("unblock json.tmp");
    std::fs::remove_dir(&linked_tmp_blocker).expect("unblock linked json.tmp");
    let (retry_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &(fixture.project.clone(), fixture.source.clone()),
        &(fixture.project.clone(), dest.clone()),
        &opts,
    )
    .expect("retry after clearing repoint failure");
    assert_eq!(retry_result["counts"]["pages"], 1);
    let on_disk_after =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &page_id)
            .expect("page on disk after retry");
    assert_eq!(on_disk_after.session_ref, dest_ref);
    let linked_after =
        crate::visual_pages::read_import_page_record(&fixture.state.paths.root_dir, &linked_id)
            .expect("linked on disk after retry");
    assert_eq!(linked_after.session_ref, dest_ref);
    assert!(
        crate::session_chat_open_questions::read_published_page_ids(&db, &fixture.project, &dest)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&page_id)),
        "retry must move page onto dest"
    );
    assert!(
        crate::session_chat_open_questions::read_linked_page_ids(&db, &fixture.project, &dest)
            .iter()
            .any(|id| id.eq_ignore_ascii_case(&linked_id)),
        "retry must move linked section onto dest"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handoff_transfer_does_not_abba_with_concurrent_digest_writes() {
    let fixture = HandoffFixture::new();
    fixture.seed_source_work();
    let source_key = (fixture.project.clone(), fixture.source.clone());
    let bystander_key = (fixture.project.clone(), fixture.bystander.clone());

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    crate::coordinators::record_coordinator_digest(&db, &source_key, "source-handoff-digest-1");
    crate::coordinators::record_coordinator_digest(&db, &source_key, "source-handoff-digest-2");
    crate::coordinators::record_coordinator_digest(&db, &bystander_key, "bystander-drop-0");
    crate::coordinators::record_coordinator_digest(&db, &bystander_key, "bystander-drop-1");
    drop(db);

    let (status, prepared) = fixture
        .call_handoff(
            &fixture.state.auth_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "title": "Digest Lock Order Target",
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

    let storm_ready = Arc::new(Barrier::new(2));
    let storm_ready_bg = storm_ready.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    let paths_bg = fixture.state.paths.clone();
    let bystander_bg = bystander_key.clone();

    // Synchronize the concurrent digest writer before starting `/api/roleHandoff` `transfer`,
    // then continuously exercise `record_coordinator_digest` and `forget_coordinator_digest`
    // throughout the entire `presentation_write` (`BEGIN IMMEDIATE`) transfer while bounding
    // live entries below `DIGEST_MAX_LINES` (40). Any ABBA deadlock triggers SQLITE_BUSY and
    // drops a write, caught structurally below with no wall-clock threshold.
    let digest_storm = tokio::task::spawn_blocking(move || {
        let db = crate::storage::open_gxserver_database_with_busy_timeout(
            &paths_bg,
            Duration::from_secs(1),
        )
        .expect("storm db");
        storm_ready_bg.wait();
        let mut expected_present = Vec::new();
        let mut expected_absent = Vec::new();
        let mut i = 0usize;
        while !stop_bg.load(Ordering::Acquire) || i < 6 {
            let line = format!("storm-digest-{i}");
            crate::coordinators::record_coordinator_digest(&db, &bystander_bg, &line);
            expected_present.push(line);
            if i < 2 {
                let seeded = format!("bystander-drop-{i}");
                crate::coordinators::forget_coordinator_digest(
                    &db,
                    &bystander_bg,
                    std::slice::from_ref(&seeded),
                );
                expected_absent.push(seeded);
            } else if expected_present.len() > 16 {
                let oldest = expected_present.remove(0);
                crate::coordinators::forget_coordinator_digest(
                    &db,
                    &bystander_bg,
                    std::slice::from_ref(&oldest),
                );
                expected_absent.push(oldest);
            }
            i += 1;
            if i >= 6 {
                std::thread::yield_now();
            }
        }
        (expected_present, expected_absent)
    });

    tokio::task::spawn_blocking(move || storm_ready.wait())
        .await
        .expect("storm ready barrier");

    let (status, transferred) = tokio::time::timeout(
        Duration::from_secs(30),
        fixture.call_handoff(
            &fixture.state.auth_token,
            json!({
                "op": "transfer",
                "handoffId": handoff_id,
            }),
        ),
    )
    .await
    .expect("handoff transfer with concurrent digest writes must not deadlock");
    stop.store(true, Ordering::Release);
    let (expected_present, expected_absent) =
        tokio::time::timeout(Duration::from_secs(30), digest_storm)
            .await
            .expect("digest storm must finish promptly")
            .expect("digest storm join");

    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    assert_eq!(transferred["result"]["state"], "transferred");

    let verify_db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("verify");
    let dest_key = (fixture.project.clone(), target_session_id);
    assert!(
        crate::coordinators::untold_coordinator_digest(&verify_db, &source_key).is_empty(),
        "source digest lines must be drained after transfer"
    );
    let dest_lines = crate::coordinators::untold_coordinator_digest(&verify_db, &dest_key);
    assert!(dest_lines.contains(&"source-handoff-digest-1".to_string()));
    assert!(dest_lines.contains(&"source-handoff-digest-2".to_string()));

    let bystander_lines =
        crate::coordinators::untold_coordinator_digest(&verify_db, &bystander_key);
    assert!(
        !expected_present.is_empty(),
        "expected concurrent digest writes during handoff transfer"
    );
    for line in &expected_absent {
        assert!(
            !bystander_lines.contains(line),
            "concurrent forget_coordinator_digest for `{line}` was lost to SQLITE_BUSY"
        );
    }
    for line in &expected_present {
        assert!(
            bystander_lines.contains(line),
            "concurrent record_coordinator_digest for `{line}` was lost to SQLITE_BUSY"
        );
    }
}

#[test]
fn v1_to_v2_upgrade_carries_over_saved_model_and_effort() {
    let fixture = HandoffFixture::new();
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repository = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());

    // Set a v1 coordinator session pinned to Claude Opus 5.6 (High) via agentModelPin.
    let v1_session = repository
        .create_session(
            json!({
                "agentId": "claude",
                "kind": "agent",
                "projectId": fixture.project,
                "title": "Scratch Coordinator",
                "runtimeSettings": {
                    "agentModelPin": {
                        "origin": "session",
                        "model": "claude-opus-5-6",
                        "effort": "high"
                    }
                }
            })
            .as_object()
            .expect("params"),
            true,
        )
        .expect("v1 session")["sessionId"]
        .as_str()
        .expect("v1 session id")
        .to_string();
    insert_coordinator(&db, &fixture.project, &v1_session, "Scratch goal", "")
        .expect("insert v1 coordinator");
    stamp_coordinator(
        &db,
        &(fixture.project.clone(), v1_session.clone()),
        CoordinatorVersion::V1,
    )
    .expect("stamp v1");

    let (result, _followup) = crate::coordinators::execute_v1_to_v2_conversion(
        &fixture.state,
        &db,
        &repository,
        &(fixture.project.clone(), v1_session.clone()),
        &crate::coordinators::UpgradeOptions {
            import_work: false,
            no_page: true,
            no_note: true,
            ..Default::default()
        },
        false,
    )
    .expect("upgrade v1 -> v2");

    let new_sid = result["newSessionId"].as_str().expect("newSessionId");
    let new_session = repository
        .get_session(&fixture.project, new_sid)
        .expect("get new session")
        .expect("new session exists");
    assert_eq!(
        new_session["runtimeSettings"]["agentModelPin"]["origin"].as_str(),
        Some("session"),
        "upgraded v2 coordinator must explicitly pin the carried model rather than falling back to default"
    );
    assert_eq!(
        new_session["runtimeSettings"]["agentModelPin"]["model"].as_str(),
        Some("claude-opus-5-6"),
        "upgraded v2 coordinator must carry over the v1 coordinator's Opus model"
    );
    assert_eq!(
        new_session["runtimeSettings"]["agentModelPin"]["effort"].as_str(),
        Some("high"),
        "upgraded v2 coordinator must carry over the v1 coordinator's High effort"
    );
}

#[test]
fn coordinator_import_reports_skipped_and_moved_scheduled_reminders() {
    let fixture = HandoffFixture::new();
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repository = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());

    let dest = repository
        .create_session(
            json!({
                "agentId": "claude",
                "kind": "agent",
                "projectId": fixture.project,
                "title": "V2 Replacement",
            })
            .as_object()
            .expect("params"),
            true,
        )
        .expect("dest session")["sessionId"]
        .as_str()
        .expect("dest sessionId")
        .to_string();
    insert_coordinator(&db, &fixture.project, &dest, "", "").expect("insert dest coordinator");
    stamp_coordinator(
        &db,
        &(fixture.project.clone(), dest.clone()),
        CoordinatorVersion::V2,
    )
    .expect("stamp dest v2");

    // Seed a pending scheduled reminder on the source coordinator.
    let now = now_iso();
    db.execute(
        "INSERT INTO agent_reminders \
         (reminderId, number, projectId, sessionId, agentId, agentSessionId, setBy, message, dueAt, status, createdAt, updatedAt) \
         VALUES ('rem-test-2798', 42, ?1, ?2, 'claude', 'old-agent-sid', 'Source Coordinator', 'Check release status', '2026-12-31T12:00:00Z', 'pending', ?3, ?3)",
        rusqlite::params![fixture.project, fixture.source, now],
    )
    .expect("insert pending reminder");

    // Seed a queued chat prompt on source too.
    crate::session_chat_queue::enqueue_session_chat_prompt(
        &db,
        &fixture.project,
        &fixture.source,
        "Queued follow-up",
        false,
    )
    .expect("enqueue prompt");

    // 1. When a coordinator imports by itself (`transfer_pending: false`), the reminder and
    //    queued prompt stay on the source coordinator AND are explicitly listed as skipped.
    let non_owner_opts = ImportOptions {
        transfer_pending: false,
        no_page: true,
        no_note: true,
        ..Default::default()
    };
    let (non_owner_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &(fixture.project.clone(), fixture.source.clone()),
        &(fixture.project.clone(), dest.clone()),
        &non_owner_opts,
    )
    .expect("run non-owner coordinator import");

    assert_eq!(non_owner_result["counts"]["scheduledReminders"], 0);
    assert_eq!(non_owner_result["counts"]["skippedScheduledReminders"], 1);
    let skipped_rems = non_owner_result["skippedScheduledReminders"]
        .as_array()
        .expect("skippedScheduledReminders array");
    assert_eq!(skipped_rems.len(), 1);
    assert_eq!(skipped_rems[0]["tag"], "rem-42");

    let skipped = non_owner_result["receipt"]["skipped"]
        .as_array()
        .expect("receipt.skipped array");
    assert!(
        skipped.iter().any(|row| row["kind"] == "scheduledReminder"
            && row["id"] == "rem-42"
            && row["reason"] == "requiresOwnerOrUpgrade"),
        "skipped reminder must be recorded in receipt.skipped: {skipped:?}"
    );
    assert!(
        skipped
            .iter()
            .any(|row| row["kind"] == "queuedPrompt" && row["reason"] == "requiresOwnerOrUpgrade"),
        "skipped queued prompt must be recorded in receipt.skipped: {skipped:?}"
    );

    let owner_before: String = db
        .query_row(
            "SELECT sessionId FROM agent_reminders WHERE reminderId = 'rem-test-2798'",
            [],
            |row| row.get(0),
        )
        .expect("read reminder owner");
    assert_eq!(owner_before, fixture.source);

    // 2. When the owner or local upgrade runs the import (`transfer_pending: true`), the
    //    reminder moves cleanly onto `dest`, drops the stale source agentSessionId, and is
    //    reported in `scheduledReminders`.
    let owner_opts = ImportOptions {
        transfer_pending: true,
        no_page: true,
        no_note: true,
        ..Default::default()
    };
    let (owner_result, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repository,
        &(fixture.project.clone(), fixture.source.clone()),
        &(fixture.project.clone(), dest.clone()),
        &owner_opts,
    )
    .expect("run owner coordinator import");

    assert_eq!(owner_result["counts"]["scheduledReminders"], 1);
    let moved_rems = owner_result["scheduledReminders"]
        .as_array()
        .expect("scheduledReminders array");
    assert_eq!(moved_rems.len(), 1);
    assert_eq!(moved_rems[0]["tag"], "rem-42");
    assert_eq!(moved_rems[0]["message"], "Check release status");

    let (owner_after, owner_agent_sid): (String, Option<String>) = db
        .query_row(
            "SELECT sessionId, agentSessionId FROM agent_reminders WHERE reminderId = 'rem-test-2798'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read moved reminder");
    assert_eq!(owner_after, dest);
    assert_eq!(
        owner_agent_sid, None,
        "moved reminder must not keep stale source agentSessionId"
    );
}
