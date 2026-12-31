//! `/api/events` over a real loopback WebSocket: what each `stream` mode delivers, what its
//! client commands may start, and that a closed socket leaves nothing subscribed.

use super::*;
use axum::{routing::any, Router};
use tokio_tungstenite::tungstenite::{self, Message as WsMessage};

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// How long a socket must stay silent before a test concludes nothing more is coming.
const QUIET: Duration = Duration::from_millis(500);
/// How long a frame the test expects may take (the snapshot is built on a loaded machine too).
const EXPECTED: Duration = Duration::from_secs(5);

async fn serve(state: Arc<AppState>) -> std::net::SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("listener");
    let address = listener.local_addr().expect("address");
    let app = Router::new()
        .route("/api/events", any(handle_events))
        .with_state(state);
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    address
}

async fn connect(address: std::net::SocketAddr, token: &str, stream: Option<&str>) -> Client {
    let stream = stream
        .map(|name| format!("&stream={name}"))
        .unwrap_or_default();
    let url = format!(
        "ws://{address}/api/events?authToken={token}&protocolVersion={GXSERVER_PROTOCOL_VERSION}{stream}"
    );
    tokio_tungstenite::connect_async(url)
        .await
        .expect("connect")
        .0
}

/// The next application frame as parsed JSON, or `None` when nothing arrives within `wait`.
async fn frame_within(client: &mut Client, wait: Duration) -> Option<Value> {
    loop {
        let frame = tokio::time::timeout(wait, client.next()).await.ok()??;
        if let Ok(WsMessage::Text(text)) = frame {
            let value: Value = serde_json::from_str(text.as_str()).expect("json frame");
            return Some(value);
        }
    }
}

/// The next application frame's `type`, or `None` when nothing arrives within `wait`.
async fn type_within(client: &mut Client, wait: Duration) -> Option<String> {
    frame_within(client, wait)
        .await
        .and_then(|value| value["type"].as_str().map(str::to_string))
}

async fn next_type(client: &mut Client) -> Option<String> {
    type_within(client, EXPECTED).await
}

/// Every frame type until the socket stays quiet.
async fn drain(client: &mut Client) -> Vec<String> {
    let mut types = Vec::new();
    while let Some(event_type) = type_within(client, QUIET).await {
        types.push(event_type);
    }
    types
}

/// Asserts the socket delivers exactly `expected`: each expected frame may take `EXPECTED`,
/// then the socket must stay quiet for `QUIET`, so a slow frame is not mistaken for silence.
async fn expect_frames(client: &mut Client, expected: &[&str]) {
    let mut types = Vec::with_capacity(expected.len());
    while types.len() < expected.len() {
        let Some(event_type) = next_type(client).await else {
            break;
        };
        types.push(event_type);
    }
    types.extend(drain(client).await);
    assert_eq!(types, expected);
}

async fn send(client: &mut Client, message: Value) {
    client
        .send(WsMessage::Text(message.to_string().into()))
        .await
        .expect("send");
}

/// Everything the hub carries in normal use: a presentation delta, a chat frame, the model
/// catalog, a feed change and the daemon stopping.
fn broadcast_mixed_events(state: &AppState) {
    state
        .event_hub
        .broadcast(json!({ "type": "presentationDelta", "revision": 2 }));
    state.event_hub.broadcast(json!({
        "type": "sessionChatAppended", "projectId": "P-stream", "sessionId": "S-stream",
    }));
    state.event_hub.broadcast(json!({
        "type": crate::agent_model_catalog::AGENT_MODEL_CATALOG_CHANGED_EVENT_TYPE,
    }));
    crate::notification_feed::broadcast_notification_feed_changed(state);
    broadcast_server_stopping(state);
}

#[tokio::test]
async fn notification_stream_keeps_the_handshake_and_only_feed_and_lifecycle_events() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;
    let mut client = connect(address, &state.auth_token, Some("notifications")).await;

    assert_eq!(
        next_type(&mut client).await.as_deref(),
        Some("eventStreamReady")
    );
    // Commands a full socket answers start nothing here: no snapshot, no chat follower.
    send(
        &mut client,
        json!({ "type": "subscribePresentation", "rendererCommands": true }),
    )
    .await;
    send(
        &mut client,
        json!({ "type": "subscribeSessionChat", "projectId": "P-stream", "sessionId": "S-stream" }),
    )
    .await;
    send(&mut client, json!({ "type": "not json at all" })).await;
    client
        .send(WsMessage::Text("{ malformed".into()))
        .await
        .expect("send malformed");
    tokio::time::sleep(QUIET).await;
    broadcast_mixed_events(&state);

    expect_frames(&mut client, &["notificationFeedChanged", "serverStopping"]).await;
    // The socket is still open after the ignored commands.
    crate::notification_feed::broadcast_notification_feed_changed(&state);
    assert_eq!(
        next_type(&mut client).await.as_deref(),
        Some("notificationFeedChanged")
    );
    // Remote screen state changes pass on the narrow notification socket too (`remoteScreenStatePush`),
    // while chat frames and presentation deltas stay filtered out.
    state.event_hub.broadcast(json!({
        "type": "sessionChatAppended", "projectId": "P-stream", "sessionId": "S-stream",
    }));
    state.event_hub.broadcast(json!({
        "type": "remoteScreenStateChanged",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "enabled": true,
        "locked": true,
    }));
    expect_frames(&mut client, &["remoteScreenStateChanged"]).await;
}

#[tokio::test]
async fn the_full_and_chat_streams_are_unchanged() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;

    let mut full = connect(address, &state.auth_token, None).await;
    assert_eq!(
        next_type(&mut full).await.as_deref(),
        Some("eventStreamReady")
    );
    // The model catalog may follow when this process has one; the snapshot comes after it.
    let _ = drain(&mut full).await;
    send(&mut full, json!({ "type": "subscribePresentation" })).await;
    assert_eq!(
        next_type(&mut full).await.as_deref(),
        Some("presentationSnapshot")
    );

    let mut chat = connect(address, &state.auth_token, Some("sessionChat")).await;
    assert_eq!(
        next_type(&mut chat).await.as_deref(),
        Some("eventStreamReady")
    );
    send(
        &mut chat,
        json!({ "type": "subscribeSessionChat", "projectId": "P-stream", "sessionId": "S-stream" }),
    )
    .await;
    tokio::time::sleep(QUIET).await;
    let _ = drain(&mut chat).await;
    broadcast_mixed_events(&state);

    expect_frames(
        &mut full,
        &[
            "presentationDelta",
            "sessionChatAppended",
            crate::agent_model_catalog::AGENT_MODEL_CATALOG_CHANGED_EVENT_TYPE,
            "notificationFeedChanged",
            "serverStopping",
        ],
    )
    .await;
    expect_frames(
        &mut chat,
        &[
            "sessionChatAppended",
            crate::agent_model_catalog::AGENT_MODEL_CATALOG_CHANGED_EVENT_TYPE,
        ],
    )
    .await;
}

#[tokio::test]
async fn the_notification_stream_keeps_the_auth_and_protocol_gates() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;
    let status = |url: String| async move {
        match tokio_tungstenite::connect_async(url).await {
            Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
            other => panic!("expected an HTTP refusal, got {:?}", other.map(|_| ())),
        }
    };
    assert_eq!(
        status(format!(
            "ws://{address}/api/events?protocolVersion={GXSERVER_PROTOCOL_VERSION}&stream=notifications"
        ))
        .await,
        401
    );
    assert_eq!(
        status(format!(
            "ws://{address}/api/events?authToken={}&protocolVersion=999&stream=notifications",
            state.auth_token
        ))
        .await,
        426
    );
}

#[tokio::test]
async fn a_closed_notification_socket_leaves_no_hub_subscriber() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;
    let mut client = connect(address, &state.auth_token, Some("notifications")).await;
    assert_eq!(
        next_type(&mut client).await.as_deref(),
        Some("eventStreamReady")
    );
    assert_eq!(state.event_hub.subscriber_count(), 1);
    client.close(None).await.expect("close");
    drop(client);
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.event_hub.subscriber_count() > 0 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state.event_hub.subscriber_count(), 0);
}

#[tokio::test]
async fn notification_stream_drops_three_writing_agents_while_delivering_remote_screen_state() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;

    let connect_raw = |query: &str| {
        let url = format!(
            "ws://{address}/api/events?authToken={}&protocolVersion={GXSERVER_PROTOCOL_VERSION}{query}",
            state.auth_token
        );
        async move {
            tokio_tungstenite::connect_async(url)
                .await
                .expect("connect")
                .0
        }
    };

    let mut before_plain = connect_raw("").await;
    let mut before_deflate = connect_raw("&encoding=deflate").await;
    let mut after_notif = connect_raw("&stream=notifications").await;

    // Drain initial handshake frames (`eventStreamReady`, optional `agentModelCatalogChanged`).
    async fn drain_bytes(client: &mut Client, wait: Duration) -> (usize, usize) {
        let mut frames = 0usize;
        let mut bytes = 0usize;
        while let Ok(Some(Ok(msg))) = tokio::time::timeout(wait, client.next()).await {
            match msg {
                WsMessage::Text(t) => {
                    frames += 1;
                    bytes += t.len();
                }
                WsMessage::Binary(b) => {
                    frames += 1;
                    bytes += b.len();
                }
                _ => {}
            }
        }
        (frames, bytes)
    }

    let _ = drain_bytes(&mut before_plain, Duration::from_millis(150)).await;
    let _ = drain_bytes(&mut before_deflate, Duration::from_millis(150)).await;
    let _ = drain_bytes(&mut after_notif, Duration::from_millis(150)).await;

    // Simulate 3 agents actively writing chat turns & presentation deltas for 2.0 s.
    let window = Duration::from_secs(2);
    let hub = state.event_hub.clone();
    let server_id = state.metadata.server_id.clone();
    let producer = tokio::spawn(async move {
        let start = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let mut seq = 1u64;
        while start.elapsed() < window {
            tick.tick().await;
            for agent in 1..=3u32 {
                let text = format!(
                    "Agent {agent} step {seq}: inspecting src/remoteScreen/stateStream.ts and verifying \
                     delta frame #{seq} across active workspace files with token chunk {:016x}.",
                    seq.wrapping_mul(2654435761) ^ u64::from(agent)
                );
                hub.broadcast(json!({
                    "type": "sessionChatAppended",
                    "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                    "serverId": server_id,
                    "projectId": format!("P-agent-{agent}"),
                    "sessionId": format!("S-agent-{agent}"),
                    "epoch": 1,
                    "seq": seq,
                    "row": {
                        "id": format!("row-{agent}-{seq}"),
                        "kind": "assistant",
                        "text": text,
                    }
                }));
            }
            if seq % 5 == 0 {
                hub.broadcast(json!({
                    "type": "presentationDelta",
                    "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                    "serverId": server_id,
                    "revision": seq,
                    "delta": { "sessionActivity": "working", "seq": seq }
                }));
            }
            seq += 1;
        }
    });

    producer.await.expect("producer");
    let (plain_frames, plain_bytes) =
        drain_bytes(&mut before_plain, Duration::from_millis(250)).await;
    let (deflate_frames, deflate_bytes) =
        drain_bytes(&mut before_deflate, Duration::from_millis(250)).await;
    let (notif_agent_frames, notif_agent_bytes) =
        drain_bytes(&mut after_notif, Duration::from_millis(250)).await;

    // Now broadcast one real `remoteScreenStateChanged` event and verify `stream=notifications` delivers it.
    state.event_hub.broadcast(json!({
        "type": "remoteScreenStateChanged",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "enabled": true,
        "locked": true,
    }));
    assert_eq!(
        next_type(&mut after_notif).await.as_deref(),
        Some("remoteScreenStateChanged")
    );

    let scale = 60.0 / window.as_secs_f64();
    eprintln!(
        "3-AGENT BENCH (2s -> per min): BEFORE full plain = {} B ({:.1} KB/min, {} frames) | \
         BEFORE full deflate = {} B ({:.1} KB/min, {} frames) | \
         AFTER stream=notifications = {} B ({:.1} KB/min, {} frames from 3 agents)",
        plain_bytes,
        (plain_bytes as f64 * scale) / 1024.0,
        plain_frames,
        deflate_bytes,
        (deflate_bytes as f64 * scale) / 1024.0,
        deflate_frames,
        notif_agent_bytes,
        (notif_agent_bytes as f64 * scale) / 1024.0,
        notif_agent_frames,
    );

    assert!(
        plain_bytes > 10_000,
        "full stream must carry the 3 writing agents"
    );
    assert!(
        deflate_bytes > 1_000,
        "deflated full stream still carries the 3 writing agents"
    );
    assert_eq!(
        notif_agent_frames, 0,
        "notification stream must receive 0 agent chat frames"
    );
    assert_eq!(
        notif_agent_bytes, 0,
        "notification stream must receive 0 bytes from writing agents"
    );
}

#[tokio::test]
async fn notification_stream_strips_remote_screen_state_payload_while_full_stream_keeps_it() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;

    let mut notif = connect(address, &state.auth_token, Some("notifications")).await;
    assert_eq!(
        next_type(&mut notif).await.as_deref(),
        Some("eventStreamReady")
    );
    let mut full = connect(address, &state.auth_token, None).await;
    assert_eq!(
        next_type(&mut full).await.as_deref(),
        Some("eventStreamReady")
    );
    let _ = drain(&mut full).await;

    state.event_hub.broadcast(json!({
        "type": "remoteScreenStateChanged",
        "protocolVersion": GXSERVER_PROTOCOL_VERSION,
        "serverId": state.metadata.server_id.clone(),
        "enabled": true,
        "locked": false,
        "running": true,
        "viewerName": "Personal Phone",
        "viewerDeviceId": "dev-123",
        "windowTitle": "Private Payroll Sheet",
        "scope": { "kind": "window", "windowId": 42, "title": "Private Payroll Sheet" },
        "viewers": [{ "deviceId": "dev-123", "deviceName": "Personal Phone" }],
        "devices": [{ "deviceId": "dev-123", "deviceName": "Personal Phone", "state": "approved" }],
        "pendingApprovals": [{ "approvalId": "apr-1", "deviceName": "Guest Tablet" }],
    }));

    let notif_frame = frame_within(&mut notif, EXPECTED)
        .await
        .expect("notification socket must receive remoteScreenStateChanged");
    let full_frame = frame_within(&mut full, EXPECTED)
        .await
        .expect("full socket must receive remoteScreenStateChanged");

    // Notification socket carries only the standard frame envelope (type + protocolVersion + serverId):
    // zero viewer names, allowed device lists, window titles, or status payload.
    let notif_obj = notif_frame.as_object().expect("json object");
    assert_eq!(
        notif_obj.get("type").and_then(Value::as_str),
        Some("remoteScreenStateChanged")
    );
    assert_eq!(
        notif_obj.get("protocolVersion").and_then(Value::as_u64),
        Some(GXSERVER_PROTOCOL_VERSION)
    );
    assert_eq!(
        notif_obj.get("serverId").and_then(Value::as_str),
        Some(state.metadata.server_id.as_str())
    );
    let mut keys: Vec<&str> = notif_obj.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec!["protocolVersion", "serverId", "type"],
        "notification stream must strip all remoteScreenStateChanged payload fields, got: {notif_frame}"
    );

    // Full event stream (desktop) keeps the entire payload unchanged.
    assert_eq!(
        full_frame.get("viewerName").and_then(Value::as_str),
        Some("Personal Phone")
    );
    assert_eq!(
        full_frame.get("windowTitle").and_then(Value::as_str),
        Some("Private Payroll Sheet")
    );
    assert!(full_frame.get("devices").is_some());
    assert!(full_frame.get("viewers").is_some());
}

async fn wait_for_viewers(state: &AppState, expected: usize) {
    let deadline = Instant::now() + EXPECTED;
    while state.event_hub.viewer_count() != expected && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(state.event_hub.viewer_count(), expected);
}

/// Whether Auto Sleep would run now, at a time no client's report of what it shows still covers.
fn auto_sleep_runs(state: &AppState) -> bool {
    let long_after_any_report = chrono::Utc::now().timestamp_millis() + 60 * 60 * 1_000;
    crate::session_auto_sleep::sweep_allowed(state.event_hub.viewer_count(), long_after_any_report)
}

/// With the app closed only gxserver's own listeners and a phone's notification socket are left:
/// neither has a chat on screen, so Auto Sleep runs.
#[tokio::test]
async fn auto_sleep_runs_while_only_gxserver_and_notification_sockets_listen() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let _script_service = state.event_hub.subscribe();
    let address = serve(state.clone()).await;
    let mut phone = connect(address, &state.auth_token, Some("notifications")).await;
    assert_eq!(
        next_type(&mut phone).await.as_deref(),
        Some("eventStreamReady")
    );
    assert_eq!(state.event_hub.subscriber_count(), 2);
    assert_eq!(state.event_hub.viewer_count(), 0);
    assert!(auto_sleep_runs(&state));
}

/// The app or the web build (the full stream), an open chat, and a phone's sessions list each hold
/// Auto Sleep off until they close, however they close.
#[tokio::test]
async fn auto_sleep_waits_for_every_client_that_can_show_a_chat() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;
    for stream in [None, Some("sessionChat"), Some("sessionsList")] {
        let mut client = connect(address, &state.auth_token, stream).await;
        wait_for_viewers(&state, 1).await;
        assert!(!auto_sleep_runs(&state), "{stream:?}");
        client.close(None).await.expect("close");
        drop(client);
        wait_for_viewers(&state, 0).await;
        assert!(auto_sleep_runs(&state), "{stream:?}");

        // Gone without a goodbye, as a killed app leaves it.
        let client = connect(address, &state.auth_token, stream).await;
        wait_for_viewers(&state, 1).await;
        drop(client);
        wait_for_viewers(&state, 0).await;
    }
}

/// Opens a chat socket whose request brings `first` itself.
async fn connect_with_first(address: std::net::SocketAddr, token: &str, first: &str) -> Client {
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("authToken", token)
        .append_pair("protocolVersion", &GXSERVER_PROTOCOL_VERSION.to_string())
        .append_pair("stream", "sessionChat")
        .append_pair("first", first)
        .finish();
    tokio_tungstenite::connect_async(format!("ws://{address}/api/events?{query}"))
        .await
        .expect("connect")
        .0
}

/// Which of `sessions` the socket is subscribed to: one frame is broadcast for each.
async fn followed(state: &AppState, client: &mut Client, sessions: &[&str]) -> Vec<String> {
    tokio::time::sleep(QUIET).await;
    let _ = drain(client).await;
    for session in sessions {
        state.event_hub.broadcast(json!({
            "type": "sessionChatAppended", "projectId": "P-stream", "sessionId": session,
        }));
    }
    let mut heard = Vec::new();
    while let Some(frame) = frame_within(client, QUIET).await {
        if frame["type"] == "sessionChatAppended" {
            heard.extend(frame["sessionId"].as_str().map(str::to_string));
        }
    }
    heard
}

#[tokio::test]
async fn the_request_of_a_socket_can_bring_its_first_messages() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;
    let subscribe = |session: &str| json!({ "type": "subscribeSessionChat", "projectId": "P-stream", "sessionId": session });

    let first = json!([subscribe("S-one"), "not a message", subscribe("S-two")]).to_string();
    let mut client = connect_with_first(address, &state.auth_token, &first).await;
    let all = ["S-one", "S-two", "S-three"];
    assert_eq!(
        followed(&state, &mut client, &all).await,
        ["S-one", "S-two"]
    );
    // Messages sent over the socket work after them as before.
    send(&mut client, subscribe("S-three")).await;
    send(
        &mut client,
        json!({ "type": "unsubscribeSessionChat", "projectId": "P-stream", "sessionId": "S-one" }),
    )
    .await;
    assert_eq!(
        followed(&state, &mut client, &all).await,
        ["S-two", "S-three"]
    );

    // What is no list of messages, or too much, is ignored; the socket works all the same.
    let too_many = json!(vec![subscribe("S-one"); 17]).to_string();
    let too_long = json!([{ "type": "subscribeSessionChat", "projectId": "P-stream",
        "sessionId": "S-one", "note": "x".repeat(9 * 1024) }])
    .to_string();
    for first in ["{", "7", &too_many, &too_long] {
        let mut client = connect_with_first(address, &state.auth_token, first).await;
        assert!(followed(&state, &mut client, &all).await.is_empty());
        send(&mut client, subscribe("S-two")).await;
        assert_eq!(followed(&state, &mut client, &all).await, ["S-two"]);
    }
}

#[tokio::test]
async fn a_guests_first_messages_reach_only_the_shared_chat() {
    use crate::collab_shim::registry;

    let _shares = registry::test_lock().lock().await;
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let address = serve(state.clone()).await;
    let guest = format!("gxshare_{}", "f".repeat(43));
    registry::set(vec![ghostex_gx_protocol::collab_component::ShareScope {
        share_id: "share-first".to_string(),
        project_id: "P-stream".to_string(),
        session_id: "S-shared".to_string(),
        token: guest.clone(),
        viewer_ids: Vec::new(),
        images: Vec::new(),
    }]);
    let first = json!([
        { "type": "subscribeSessionChat", "projectId": "P-stream", "sessionId": "S-private" },
        { "type": "subscribePresentation" },
        { "type": "subscribeSessionChat", "projectId": "P-stream", "sessionId": "S-shared" },
    ])
    .to_string();
    let mut client = connect_with_first(address, &guest, &first).await;
    let heard = followed(&state, &mut client, &["S-private", "S-shared"]).await;
    registry::clear();
    assert_eq!(heard, ["S-shared"]);
}
