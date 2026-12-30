//! Regression test for GitHub #3525 (W1626):
//! A sleeping coordinator's subscribed chat receives waiting questions and Inbox delivery cards as
//! soon as they hit the Inbox — without waking the coordinator — removes each question everywhere
//! once answered, supports reconnect resume while sleeping, and wakes SSH long-poll fingerprints.

use super::*;
use axum::{routing::any, Router};
use tokio_tungstenite::tungstenite::Message as WsMessage;

type WsClient =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const DETAIL_TEXT: &str = "Context in plain words: Option A applies the change immediately with a clean rollback path; Option B keeps current behavior until the next window. Recommended: Option A because it is reversible and already tested.";

fn apply_thread_patch(base: &Value, patch: &Value) -> Option<Value> {
    if base.get("revision") != patch.get("baseRevision") {
        return None;
    }
    let mut next = base.clone();
    for op in patch.get("ops")?.as_array()? {
        let path = op.get("path")?.as_array()?;
        if path.is_empty() {
            continue;
        }
        let mut cur = &mut next;
        for segment in &path[..path.len() - 1] {
            cur = match segment {
                Value::String(key) => cur.as_object_mut()?.get_mut(key)?,
                Value::Number(idx) => cur.as_array_mut()?.get_mut(idx.as_u64()? as usize)?,
                _ => return None,
            };
        }
        let remove = op.get("remove").and_then(Value::as_bool) == Some(true);
        match path.last()? {
            Value::String(key) => {
                let obj = cur.as_object_mut()?;
                if remove {
                    obj.remove(key);
                } else {
                    obj.insert(key.clone(), op.get("value").cloned().unwrap_or(Value::Null));
                }
            }
            Value::Number(idx) => {
                let arr = cur.as_array_mut()?;
                let slot = arr.get_mut(idx.as_u64()? as usize)?;
                *slot = op.get("value").cloned().unwrap_or(Value::Null);
            }
            _ => return None,
        }
    }
    Some(next)
}

fn open_ask_tags_and_texts(threads: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(items) = threads.pointer("/work/items").and_then(Value::as_array) {
        for item in items {
            if let Some(asks) = item.get("asks").and_then(Value::as_array) {
                for ask in asks {
                    if ask.get("open").and_then(Value::as_bool) == Some(true) {
                        out.push((
                            ask["tag"].as_str().unwrap_or_default().to_string(),
                            ask["text"].as_str().unwrap_or_default().to_string(),
                        ));
                    }
                }
            }
        }
    }
    out
}

async fn next_chat_frame(
    client: &mut WsClient,
    project_id: &str,
    session_id: &str,
    wait: Duration,
) -> Option<Value> {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let frame = tokio::time::timeout(remaining, client.next())
            .await
            .ok()??;
        let Ok(WsMessage::Text(text)) = frame else {
            continue;
        };
        let value: Value = serde_json::from_str(text.as_str()).expect("json frame");
        if value["projectId"] == project_id && value["sessionId"] == session_id {
            return Some(value);
        }
    }
}

async fn wait_for_threads<F>(
    client: &mut WsClient,
    project_id: &str,
    session_id: &str,
    threads: &mut Value,
    deliveries: &mut Vec<Value>,
    last_pos: &mut (i64, i64),
    mut predicate: F,
) -> bool
where
    F: FnMut(&Value, &[Value]) -> bool,
{
    if predicate(threads, deliveries) {
        return true;
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Some(frame) = next_chat_frame(client, project_id, session_id, remaining).await else {
            break;
        };
        if let (Some(epoch), Some(seq)) = (frame["epoch"].as_i64(), frame["seq"].as_i64()) {
            *last_pos = (epoch, seq);
        }
        if let Some(full) = frame.get("coordinatorThreads") {
            *threads = full.clone();
        } else if let Some(patch) = frame.get("coordinatorThreadsPatch") {
            *threads = apply_thread_patch(threads, patch).expect("apply coordinatorThreadsPatch");
        }
        if let Some(list) = frame.get("inboxDeliveries").and_then(Value::as_array) {
            *deliveries = list.clone();
        }
        if predicate(threads, deliveries) {
            return true;
        }
    }
    false
}

#[tokio::test(flavor = "multi_thread")]
async fn sleeping_coordinator_chat_receives_waiting_questions_and_answers_live() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));

    // Write a minimal Claude transcript file for the sleeping coordinator.
    let transcript_path = temp.path().join("coord.jsonl");
    let transcript = format!(
        "{}\n{}\n",
        json!({
            "type": "user",
            "uuid": "u-1",
            "timestamp": "2026-12-30T12:00:00.000Z",
            "sessionId": "coord-transcript",
            "message": { "role": "user", "content": "Watch the rollout." }
        }),
        json!({
            "type": "assistant",
            "uuid": "a-1",
            "parentUuid": "u-1",
            "timestamp": "2026-12-30T12:00:05.000Z",
            "sessionId": "coord-transcript",
            "message": {
                "id": "msg_1",
                "type": "message",
                "role": "assistant",
                "model": "claude-opus-4-6",
                "content": [{ "type": "text", "text": "Worker started; going to sleep." }],
                "stop_reason": "end_turn"
            }
        }),
    );
    std::fs::write(&transcript_path, transcript).expect("write transcript");

    let (project_id, coord_id, worker_id) = {
        let db = open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({ "name": "Shop", "path": temp.path() })
                    .as_object()
                    .expect("project"),
            )
            .expect("create project");
        let project_id = project["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let coord = repository
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Shop Coordinator",
                    "lifecycleState": "sleeping",
                    "runtimeSettings": {
                        "agentName": "claude",
                        "agentSessionId": "coord-transcript",
                        "agentSessionPath": transcript_path.to_string_lossy(),
                    },
                })
                .as_object()
                .expect("coord"),
                false,
            )
            .expect("create coord");
        let coord_id = coord["sessionId"].as_str().expect("coordId").to_string();
        let worker = repository
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Billing Worker",
                    "lifecycleState": "sleeping",
                    "runtimeSettings": { "agentName": "claude" },
                })
                .as_object()
                .expect("worker"),
                false,
            )
            .expect("create worker");
        let worker_id = worker["sessionId"].as_str().expect("workerId").to_string();
        crate::coordinators::insert_coordinator(&db, &project_id, &coord_id, "Rollout", "")
            .expect("insert coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &(project_id.clone(), coord_id.clone()))
            .expect("mark v2");
        db.execute(
            "INSERT INTO coordinator_threads(projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, createdAt, updatedAt) \
             VALUES (?1, ?2, ?3, ?4, 'Billing checks', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
            rusqlite::params![project_id, worker_id, project_id, coord_id],
        )
        .expect("insert thread");
        let _ = crate::coordinators::refresh_coordinator_panels(&db, &repository);
        (project_id, coord_id, worker_id)
    };

    // Start real loopback WS server for /api/events.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = listener.local_addr().expect("addr");
    let app = Router::new()
        .route("/api/events", any(handle_events))
        .with_state(state.clone());
    let server_task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let ws_url = format!(
        "ws://{address}/api/events?authToken={}&protocolVersion={GXSERVER_PROTOCOL_VERSION}&stream=sessionChat",
        state.auth_token
    );
    let (mut client, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .expect("connect ws");
    let ready = tokio::time::timeout(Duration::from_secs(3), client.next())
        .await
        .expect("ready timeout")
        .expect("ready item")
        .expect("ready ws");
    assert!(matches!(ready, WsMessage::Text(ref t) if t.contains("eventStreamReady")));

    // Subscribe to the sleeping coordinator with coordinatorThreadsPatch enabled (desktop/web).
    client
        .send(WsMessage::Text(
            json!({
                "type": "subscribeSessionChat",
                "projectId": project_id,
                "sessionId": coord_id,
                "limit": 300,
                "coordinatorThreadsPatch": true,
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("subscribe");

    let snap = next_chat_frame(&mut client, &project_id, &coord_id, Duration::from_secs(5))
        .await
        .expect("sleeping coordinator must emit initial sessionChatSnapshot");
    assert_eq!(snap["type"], "sessionChatSnapshot");
    assert!(snap["epoch"].as_i64().unwrap_or(0) > 0);
    assert_eq!(snap["seq"], 1);
    assert_eq!(snap["screenProbed"], true);
    assert!(!snap["messages"].as_array().unwrap().is_empty());

    let mut threads = snap["coordinatorThreads"].clone();
    let mut deliveries = snap["inboxDeliveries"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut last_pos = (
        snap["epoch"].as_i64().unwrap(),
        snap["seq"].as_i64().unwrap(),
    );

    // Create work item W1 attached to the worker thread, then have the worker ask TWO questions.
    let add = route_http(
        state.clone(),
        rpc_request(
            "/api/coordinatorWork",
            &state.auth_token,
            json!({
                "params": {
                    "projectId": project_id,
                    "sessionId": coord_id,
                    "op": "add",
                    "title": "Billing rollout",
                    "threadProjectId": project_id,
                    "threadSessionId": worker_id,
                }
            }),
        ),
        "req-add".to_string(),
    )
    .await;
    assert_eq!(add.response.status(), StatusCode::OK);
    let add_body = response_json(add.response).await;
    let item_ref = add_body["result"]["ref"]
        .as_str()
        .or_else(|| add_body["result"]["work"]["ref"].as_str())
        .unwrap_or("W1")
        .to_string();

    for (req_id, text, answers) in [
        ("req-ask-1", "Should we enable auto-renew?", "Yes*,No"),
        ("req-ask-2", "Which region launches first?", "EU*,US"),
    ] {
        let ask = route_http(
            state.clone(),
            rpc_request(
                "/api/coordinatorWork",
                &state.auth_token,
                json!({
                    "params": {
                        "projectId": project_id,
                        "sessionId": worker_id,
                        "op": "ask",
                        "item": item_ref,
                        "text": text,
                        "answers": answers,
                        "detail": DETAIL_TEXT,
                    }
                }),
            ),
            req_id.to_string(),
        )
        .await;
        assert_eq!(ask.response.status(), StatusCode::OK);
    }

    // Both questions AND both Inbox delivery cards must land live on the sleeping coordinator's WS.
    assert!(
        wait_for_threads(
            &mut client,
            &project_id,
            &coord_id,
            &mut threads,
            &mut deliveries,
            &mut last_pos,
            |ct, deliv| open_ask_tags_and_texts(ct).len() == 2 && deliv.len() == 2,
        )
        .await,
        "expected 2 open questions and 2 inboxDeliveries live while sleeping; threads={threads} deliveries={deliveries:?}"
    );
    let open = open_ask_tags_and_texts(&threads);
    assert_eq!(open.len(), 2);
    assert_eq!(open[0].1, "Should we enable auto-renew?");
    assert_eq!(open[1].1, "Which region launches first?");

    // Coordinator must STILL be sleeping (never woken).
    let lifecycle = {
        let db = open_gxserver_database(&state.paths).expect("db");
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(&project_id, &coord_id)
            .expect("get coord")
            .expect("coord exists")["lifecycleState"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(lifecycle, "sleeping");

    // Answer Question 1 from the Inbox -> Question 1 clears, Question 2 stays, delivery 1 gets checked.
    let ans1 = route_http(
        state.clone(),
        rpc_request(
            "/api/coordinatorWork",
            &state.auth_token,
            json!({
                "params": {
                    "projectId": project_id,
                    "sessionId": coord_id,
                    "op": "answer",
                    "item": item_ref,
                    "ask": open[0].0,
                    "answer": "Yes",
                }
            }),
        ),
        "req-ans-1".to_string(),
    )
    .await;
    assert_eq!(ans1.response.status(), StatusCode::OK);

    assert!(
        wait_for_threads(
            &mut client,
            &project_id,
            &coord_id,
            &mut threads,
            &mut deliveries,
            &mut last_pos,
            |ct, deliv| {
                open_ask_tags_and_texts(ct).len() == 1
                    && deliv
                        .iter()
                        .filter(|d| d.get("outcome").and_then(Value::as_str) == Some("answered"))
                        .count()
                        == 1
            },
        )
        .await,
        "expected Q1 cleared and 1 delivery answered; threads={threads} deliveries={deliveries:?}"
    );

    // Answer Question 2 -> both cleared and both deliveries marked answered.
    let ans2 = route_http(
        state.clone(),
        rpc_request(
            "/api/coordinatorWork",
            &state.auth_token,
            json!({
                "params": {
                    "projectId": project_id,
                    "sessionId": coord_id,
                    "op": "answer",
                    "item": item_ref,
                    "ask": open[1].0,
                    "answer": "EU",
                }
            }),
        ),
        "req-ans-2".to_string(),
    )
    .await;
    assert_eq!(ans2.response.status(), StatusCode::OK);

    assert!(
        wait_for_threads(
            &mut client,
            &project_id,
            &coord_id,
            &mut threads,
            &mut deliveries,
            &mut last_pos,
            |ct, deliv| {
                open_ask_tags_and_texts(ct).is_empty()
                    && deliv
                        .iter()
                        .filter(|d| d.get("outcome").and_then(Value::as_str) == Some("answered"))
                        .count()
                        == 2
            },
        )
        .await,
        "expected all questions cleared and both deliveries answered; threads={threads} deliveries={deliveries:?}"
    );

    // Phone reconnect / resume while sleeping: disconnect, ask Question 3 while lingering, reconnect
    // with `resume` and assert `sessionChatResumed` + missed state frame deliver Question 3.
    let saved_pos = last_pos;
    drop(client);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let ask3 = route_http(
        state.clone(),
        rpc_request(
            "/api/coordinatorWork",
            &state.auth_token,
            json!({
                "params": {
                    "projectId": project_id,
                    "sessionId": worker_id,
                    "op": "ask",
                    "item": item_ref,
                    "text": "Reconnect question while sleeping?",
                    "answers": "Approve*,Skip",
                    "detail": DETAIL_TEXT,
                }
            }),
        ),
        "req-ask-3".to_string(),
    )
    .await;
    assert_eq!(ask3.response.status(), StatusCode::OK);

    let (mut phone, _) = tokio_tungstenite::connect_async(&ws_url)
        .await
        .expect("reconnect phone ws");
    let _ = tokio::time::timeout(Duration::from_secs(3), phone.next()).await;
    phone
        .send(WsMessage::Text(
            json!({
                "type": "subscribeSessionChat",
                "projectId": project_id,
                "sessionId": coord_id,
                "limit": 300,
                "resume": {
                    "serverId": state.metadata.server_id,
                    "epoch": saved_pos.0,
                    "seq": saved_pos.1,
                },
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("resume subscribe");

    let resumed = next_chat_frame(&mut phone, &project_id, &coord_id, Duration::from_secs(5))
        .await
        .expect("resumed frame");
    assert_eq!(resumed["type"], "sessionChatResumed");
    let missed = next_chat_frame(&mut phone, &project_id, &coord_id, Duration::from_secs(5))
        .await
        .expect("missed state frame after resume");
    assert_eq!(missed["type"], "sessionChatState");
    let missed_open = open_ask_tags_and_texts(&missed["coordinatorThreads"]);
    assert_eq!(missed_open.len(), 1);
    assert_eq!(missed_open[0].1, "Reconnect question while sleeping?");
    drop(phone);

    // Phone legacy SSH long-poll fingerprint: a coordinator-owned question (which does not write
    // `inboxDeliveries`) must still move `resolve_session_chat_read_state`'s fingerprint.
    let fp_before = crate::session_chat_read::resolve_session_chat_read_state(
        &state,
        &project_id,
        &coord_id,
        None,
    )
    .expect("read before")
    .fingerprint;
    let coord_ask = route_http(
        state.clone(),
        rpc_request(
            "/api/coordinatorWork",
            &state.auth_token,
            json!({
                "params": {
                    "projectId": project_id,
                    "sessionId": coord_id,
                    "op": "ask",
                    "item": item_ref,
                    "text": "Coordinator-owned long-poll check?",
                    "answers": "Ok*,Later",
                    "detail": DETAIL_TEXT,
                }
            }),
        ),
        "req-ask-coord".to_string(),
    )
    .await;
    assert_eq!(coord_ask.response.status(), StatusCode::OK);
    let fp_after = crate::session_chat_read::resolve_session_chat_read_state(
        &state,
        &project_id,
        &coord_id,
        None,
    )
    .expect("read after")
    .fingerprint;
    assert_ne!(
        fp_before, fp_after,
        "coordinator panel change must move the long-poll fingerprint while sleeping"
    );

    // Coordinator remained sleeping through every subscribe, ask, answer, resume, and read.
    let lifecycle_final = {
        let db = open_gxserver_database(&state.paths).expect("db");
        DomainRepository::new(&db, state.metadata.server_id.as_str())
            .get_session(&project_id, &coord_id)
            .expect("get coord")
            .expect("coord exists")["lifecycleState"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(lifecycle_final, "sleeping");

    server_task.abort();
}
