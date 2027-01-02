use super::*;
use std::sync::{atomic::AtomicUsize, Arc};

const ENDPOINT: &str = "/api/sendSessionChatMessage";

/// Disconnect while the receipt is blocked. Even a second request during that wait
/// must get the first result, and the receipt must survive losing the in-memory guard.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_receipt_after_delivery_never_repeats_dispatch() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let id = uuid::Uuid::new_v4().to_string();
    let key = SendRequestKey::new("P1", "G1", &id);
    let body = json!({"params":{"projectId":"P1","sessionId":"G1","sendRequestId":id}});
    let calls = Arc::new(AtomicUsize::new(0));
    let request = |signal: Option<(
        tokio::sync::oneshot::Sender<()>,
        tokio::sync::oneshot::Receiver<()>,
    )>| {
        let calls = Arc::clone(&calls);
        let state = Arc::clone(&state);
        let body = body.clone();
        tokio::spawn(async move {
            send_once(
                &state,
                ENDPOINT.into(),
                "request".into(),
                &body,
                move |_, endpoint, request, _| async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    if let Some((accepted, release)) = signal {
                        accepted.send(()).unwrap();
                        release.await.unwrap();
                    }
                    routed_json(
                        Some(endpoint),
                        StatusCode::OK,
                        rpc_success(request, json!({"accepted":true})),
                    )
                },
            )
            .await
        })
    };
    let (accepted, delivered) = tokio::sync::oneshot::channel();
    let (release, hold) = tokio::sync::oneshot::channel();
    let first = request(Some((accepted, hold)));
    tokio::time::timeout(Duration::from_secs(30), delivered)
        .await
        .unwrap()
        .unwrap();
    let writer = open_gxserver_database(&paths).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    release.send(()).unwrap();
    first.abort();
    let retry = request(None);
    // Wait for an actual SQLite busy result, not an estimate of the busy timeout.
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let log = std::fs::read_to_string(&paths.log_file).unwrap_or_default();
            if let Some(line) = log
                .lines()
                .find(|line| line.contains("sessionChatLedgerBusy"))
            {
                let entry: Value = serde_json::from_str(line).unwrap();
                assert_eq!(
                    entry["details"],
                    json!({"operation":"settle","processRole":"gxserver"})
                );
                assert!(entry["durationMs"].as_u64().unwrap() >= 5000);
                assert!(!line.contains(&id));
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert!(in_flight(&key));
    assert!(!retry.is_finished());
    writer.execute_batch("ROLLBACK").unwrap();
    for pending in [retry, request(None)] {
        let reply = tokio::time::timeout(Duration::from_secs(30), pending)
            .await
            .unwrap()
            .unwrap();
        let bytes = to_bytes(reply.response.into_body(), RESPONSE_MAX_BYTES)
            .await
            .unwrap();
        let answer: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(answer["result"]["sendRequestId"], id);
        assert_eq!(answer["result"]["accepted"], true);
        assert_eq!(answer["result"]["duplicate"], true);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        on_disk(&paths, &key).unwrap().unwrap().unwrap()["accepted"],
        true
    );
}

#[test]
fn an_unreadable_ledger_does_not_mean_a_fresh_id() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    let key = SendRequestKey::new("P1", "G1", "lookup");
    assert!(was_attempted(&paths, &key));
    crate::storage::initialize_gxserver_storage(&paths).unwrap();
    assert!(!was_attempted(&paths, &key));
    let empty = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(empty.path().to_owned()));
    std::fs::create_dir_all(&paths.root_dir).unwrap();
    // A busy lookup while choosing a destination must keep the id with the original chat.
    let writer = Connection::open(&paths.state_db_file).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    assert!(was_attempted(&paths, &key));
    writer.execute_batch("ROLLBACK").unwrap();
    assert!(was_attempted(&paths, &key));
    assert!(begin(&paths, &key, ENDPOINT, &[]).is_err());
    assert!(!in_flight(&key));
}

/// Integration of held messages, take-back and busy sends. The original request goes
/// away during the claim. A moved message with a generated ID still uses text matching.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn busy_send_preserves_identity_across_take_back_and_handoff() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let calls = Arc::new(AtomicUsize::new(0));
    let db = open_gxserver_database(&paths).unwrap();
    for generated in [false, true] {
        let session = if generated { "G12" } else { "G13" };
        let id = uuid::Uuid::new_v4().to_string();
        let key = SendRequestKey::new("P1", session, &id);
        let body = json!({"params":{"projectId":"P1","sessionId":session,"sendRequestId":id,"generatedSendRequestId":generated}});
        let request = || {
            let state = Arc::clone(&state);
            let body = body.clone();
            let calls = Arc::clone(&calls);
            tokio::spawn(async move {
                send_once(
                    &state,
                    ENDPOINT.into(),
                    "request".into(),
                    &body,
                    move |_, endpoint, request, _| async move {
                        assert_eq!(client_named_send(), !generated);
                        calls.fetch_add(1, Ordering::SeqCst);
                        routed_json(
                            Some(endpoint),
                            StatusCode::OK,
                            rpc_success(request, json!({"accepted":true})),
                        )
                    },
                )
                .await
            })
        };
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let first = request();
        tokio::time::timeout(Duration::from_secs(15), async {
            while !in_flight(&key) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
        first.abort();
        assert_eq!(take_back(&paths, &key).unwrap(), TakeBack::InFlight);
        let retry = request();
        db.execute_batch("ROLLBACK").unwrap();
        let answer = tokio::time::timeout(Duration::from_secs(30), retry)
            .await
            .unwrap()
            .unwrap();
        let bytes = to_bytes(answer.response.into_body(), RESPONSE_MAX_BYTES)
            .await
            .unwrap();
        let result: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(result["result"]["duplicate"], true);
        assert_eq!(result["result"]["sendRequestId"], id);
        assert_eq!(take_back(&paths, &key).unwrap(), TakeBack::TooLate);
        db.execute("INSERT INTO role_handoffs (handoffId,roleKind,sourceServerId,sourceProjectId,sourceSessionId,sourceGlobalRef,state,createdAt,updatedAt) VALUES (?1,'coordinator','S7k','P1',?2,?3,'committed','t','t')",params![id,session,format!("S7k:P1:{session}")]).unwrap();
        db.execute_batch("BEGIN IMMEDIATE").unwrap();
        let (routed, route) =
            crate::session_chat_send::resolve_handoff_send_body(&state, &body, true).unwrap();
        assert_eq!(routed["params"]["sessionId"], session);
        assert!(route.is_none());
        db.execute_batch("ROLLBACK").unwrap();
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// A withdrawal wins even if a late copy queues behind another SQLite writer.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn taken_back_before_detached_claim_never_dispatches() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_owned()));
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let id = uuid::Uuid::new_v4().to_string();
    let key = SendRequestKey::new("P1", "G1", &id);
    assert_eq!(take_back(&paths, &key).unwrap(), TakeBack::Done);
    let body = json!({"params":{"projectId":"P1","sessionId":"G1","sendRequestId":id}});
    let writer = open_gxserver_database(&paths).unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    let late = tokio::spawn(async move {
        send_once(
            &state,
            ENDPOINT.into(),
            "request".into(),
            &body,
            |_, _, _, _| async {
                panic!("a withdrawn message was dispatched");
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(15), async {
        while !in_flight(&key) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    writer.execute_batch("ROLLBACK").unwrap();
    let answer = tokio::time::timeout(Duration::from_secs(30), late)
        .await
        .unwrap()
        .unwrap();
    let bytes = to_bytes(answer.response.into_body(), RESPONSE_MAX_BYTES)
        .await
        .unwrap();
    let result: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(result["error"], SEND_TAKEN_BACK);
    assert!(matches!(
        begin(&paths, &key, ENDPOINT, &[]),
        Ok(Begin::TakenBack)
    ));
}
