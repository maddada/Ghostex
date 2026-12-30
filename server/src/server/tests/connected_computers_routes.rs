//! Two computers in one process: one served on a real port, the other reaching it through the
//! relay, and the token the first hands the second.

use super::*;

/// Serves `state` on a loopback port the way gxserver does, and returns its address.
async fn serve(state: Arc<AppState>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let address = listener.local_addr().expect("address");
    let app = axum::Router::new().fallback_service(tower::service_fn(move |request| {
        handle_http_request(state.clone(), request)
    }));
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    format!("http://127.0.0.1:{}", address.port())
}

fn request(method: Method, path: &str, token: &str, body: Option<Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .header(header::CONTENT_TYPE, "application/json");
    builder
        .body(
            body.map(|body| Body::from(body.to_string()))
                .unwrap_or_default(),
        )
        .expect("request")
}

pub(super) fn temp_state(server_id: &str) -> (tempfile::TempDir, Arc<AppState>) {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    (temp, test_app_state_for(paths, server_id))
}

pub(super) async fn register(state: &Arc<AppState>, params: Value) -> Value {
    let routed = route_http(
        state.clone(),
        rpc_request(
            "/api/registerConnectedComputer",
            &state.auth_token.clone(),
            json!({ "params": params }),
        ),
        "register".to_string(),
    )
    .await;
    assert_eq!(routed.response.status(), StatusCode::OK);
    response_json(routed.response).await
}

pub(super) async fn post(
    state: &Arc<AppState>,
    path: &str,
    token: &str,
    params: Value,
) -> (StatusCode, Value) {
    let routed = route_http(
        state.clone(),
        rpc_request(path, token, json!({ "params": params })),
        "test".to_string(),
    )
    .await;
    let status = routed.response.status();
    (status, response_json(routed.response).await)
}

/// The token `issuer` gives `holder_server_id`, as the desktop asks for it.
async fn grant(
    issuer: &Arc<AppState>,
    holder_server_id: &str,
    agent_access: bool,
    rotate: bool,
) -> Option<String> {
    let (status, body) = post(
        issuer,
        "/api/issueComputerGrant",
        &issuer.auth_token.clone(),
        json!({ "serverId": holder_server_id, "name": "Peer", "agentAccess": agent_access, "rotate": rotate }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["result"]["peerToken"].as_str().map(str::to_string)
}

/// Every `/api/...` path the endpoint table names.
fn every_endpoint_path() -> Vec<String> {
    let source = include_str!("../../protocol.rs");
    let table = &source[source.find("pub fn endpoint_for").expect("endpoint table")..];
    let table = &table[..table.find("\nfn descriptor(").expect("table end")];
    let mut paths: Vec<String> = table
        .split('"')
        .filter(|part| part.starts_with("/api/") && !part.contains(' '))
        .map(str::to_string)
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_agent_reaches_a_connected_computer_and_its_switch_cuts_both_ways() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_remote_dir, remote) = temp_state("S5r");
    let (_local_dir, local) = temp_state("S6l");
    let remote_url = serve(remote.clone()).await;

    // Not connected yet: a plain refusal that names where to connect it.
    let refused = route_http(
        local.clone(),
        request(
            Method::GET,
            "/api/computers/S5r/relay/api/health/server",
            &local.auth_token,
            None,
        ),
        "before".to_string(),
    )
    .await;
    assert_eq!(refused.response.status(), StatusCode::NOT_FOUND);
    let body = response_json(refused.response).await;
    assert_eq!(body["error"], "computerNotConnected");
    assert!(body["message"]
        .as_str()
        .unwrap()
        .contains("Settings > Devices"));

    // The other computer gives this one a token of its own; this one never holds its full token.
    let token_for_local = grant(&remote, "S6l", true, false).await.expect("a token");
    let (status, registered) = post(
        &local,
        "/api/registerConnectedComputer",
        &local.auth_token.clone(),
        json!({ "serverId": "S5r", "name": "Omarchy", "baseUrl": remote_url, "token": token_for_local }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        registered["result"].get("peerToken").is_none(),
        "registering hands out nothing"
    );

    // The relay answers with the other computer's own health and lists its projects.
    let health = route_http(
        local.clone(),
        request(
            Method::GET,
            "/api/computers/S5r/relay/api/health/server",
            &local.auth_token,
            None,
        ),
        "health".to_string(),
    )
    .await;
    assert_eq!(health.response.status(), StatusCode::OK);
    assert_eq!(response_json(health.response).await["serverId"], "S5r");
    let (status, projects) = post(
        &local,
        "/api/computers/S5r/relay/api/listProjects",
        &local.auth_token.clone(),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{projects}");

    // The relay forwards only the allowlist, and never another relay (A to B to C).
    for forwarded in [
        "/api/computers/S7c/relay/api/sendSessionText",
        "/api/control/stop",
        "/api/registerConnectedComputer",
        "/api/enableSshAccess",
        "/api/remotePairingCode",
        "/api/installExtension",
    ] {
        let (status, body) = post(
            &local,
            &format!("/api/computers/S5r/relay{forwarded}"),
            &local.auth_token.clone(),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{forwarded}: {body}");
    }
    let (status, _) = post(
        &remote,
        "/api/listProjects",
        &remote.auth_token.clone(),
        json!({}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "the other computer is still running"
    );

    // Only this computer's own token relays.
    let chained = route_http(
        local.clone(),
        request(
            Method::GET,
            "/api/computers/S5r/relay/api/health/server",
            &token_for_local,
            None,
        ),
        "chained".to_string(),
    )
    .await;
    assert_eq!(chained.response.status(), StatusCode::UNAUTHORIZED);

    // On the other computer, its token opens the allowlist and nothing else: every endpoint walked.
    let (status, _) = post(&remote, "/api/listProjects", &token_for_local, json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let mut walked = 0;
    for path in every_endpoint_path() {
        if crate::connected_computers::is_peer_allowed(&path) {
            continue;
        }
        let Some(endpoint) = crate::protocol::endpoint_for(&path) else {
            continue;
        };
        if !endpoint.requires_auth || endpoint.transport != crate::protocol::Transport::Http {
            // Answered without any token on the main listener, as before; the way-back listener
            // below refuses them.
            continue;
        }
        let (status, body) = post(&remote, &path, &token_for_local, json!({})).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "{path} answered a peer token: {body}"
        );
        assert_eq!(body["error"], "forbidden", "{path}");
        walked += 1;
    }
    assert!(walked > 250, "walked only {walked} endpoints");

    // The listing never shows a token or the address.
    let (_, listed) = post(
        &local,
        "/api/listConnectedComputers",
        &local.auth_token.clone(),
        json!({}),
    )
    .await;
    let listed = listed.to_string();
    assert!(listed.contains("Omarchy"));
    assert!(!listed.contains(&remote.auth_token));
    assert!(!listed.contains(&token_for_local));
    assert!(!listed.contains(&remote_url));

    // Agent access off: the relay refuses plainly, and the other computer drops the token.
    let (status, _) = post(
        &local,
        "/api/registerConnectedComputer",
        &local.auth_token.clone(),
        json!({ "serverId": "S5r", "name": "Omarchy", "agentAccess": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body) = post(
        &local,
        "/api/computers/S5r/relay/api/listProjects",
        &local.auth_token.clone(),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"], "agentAccessOff");
    assert!(body["message"].as_str().unwrap().contains("Omarchy"));
    assert_eq!(grant(&remote, "S6l", false, false).await, None);
    let (status, _) = post(&remote, "/api/listProjects", &token_for_local, json!({})).await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "a dropped token opens nothing"
    );

    // Disconnected: forgotten.
    let (status, _) = post(
        &local,
        "/api/unregisterConnectedComputer",
        &local.auth_token.clone(),
        json!({ "serverId": "S5r" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = post(
        &local,
        "/api/computers/S5r/relay/api/listProjects",
        &local.auth_token.clone(),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    crate::connected_computers::tests::reset();
}

/// The way-back listener answers only the allowlist, only to a token this computer gave, and
/// none of the routes the main listener serves before sign-in.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_way_back_listener_serves_only_the_allowlist_to_a_granted_token() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, state) = temp_state("S6w");
    let token = grant(&state, "S5w", true, false).await.expect("a token");
    let call = |method: Method, path: &str, token: &str| {
        super::peer_http::handle_peer_http_request(
            state.clone(),
            request(method, path, token, Some(json!({ "params": {} }))),
        )
    };
    let ok = call(Method::POST, "/api/listProjects", &token)
        .await
        .unwrap();
    assert_eq!(ok.status(), StatusCode::OK);
    let health = call(Method::GET, "/api/health/server", &token)
        .await
        .unwrap();
    assert_eq!(health.status(), StatusCode::OK);
    // This computer's own token is not taken here.
    let own = call(Method::POST, "/api/listProjects", &state.auth_token.clone())
        .await
        .unwrap();
    assert_eq!(own.status(), StatusCode::UNAUTHORIZED);
    // Routes served before sign-in and every other endpoint are not there at all.
    let mut walked = 0;
    for path in every_endpoint_path().into_iter().chain(
        [
            "/api/health",
            "/api/pairDevice",
            "/visual/x",
            "/open-file/x",
            "/ext/x/y",
            "/api/computers/S5w/relay/api/listProjects",
        ]
        .map(str::to_string),
    ) {
        if crate::connected_computers::is_peer_allowed(&path) {
            continue;
        }
        let refused = call(Method::POST, &path, &token).await.unwrap();
        assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{path}");
        let refused = call(Method::GET, &path, &token).await.unwrap();
        assert_eq!(refused.status(), StatusCode::NOT_FOUND, "{path}");
        walked += 1;
    }
    assert!(walked > 250, "walked only {walked}");
    // Agent access off: the token is dropped and refused.
    assert_eq!(grant(&state, "S5w", false, false).await, None);
    let dropped = call(Method::POST, "/api/listProjects", &token)
        .await
        .unwrap();
    assert_eq!(dropped.status(), StatusCode::UNAUTHORIZED);
    crate::connected_computers::tests::reset();
}

fn params(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("params object")
}

/// A project and an agent session in `state`'s own database, with its activity as hooks set it.
fn agent_session(state: &Arc<AppState>, activity: Value) -> (String, String) {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("open db");
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project_id = repository
        .create_project(&params(
            json!({ "name": "Shared", "path": std::env::temp_dir() }),
        ))
        .expect("create project")["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();
    let session = repository
        .create_session(
            &params(json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": "claude",
                "title": "Build it there",
                "lifecycleState": "running",
                "runtimeSettings": { "agentActivity": activity },
            })),
            false,
        )
        .expect("create session");
    (
        project_id,
        session["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string(),
    )
}

fn set_activity(state: &Arc<AppState>, key: &(String, String), activity: Value) {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("open db");
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), '$.agentActivity', json(?1)) WHERE projectId = ?2 AND sessionId = ?3",
        rusqlite::params![activity.to_string(), key.0, key.1],
    )
    .expect("update activity");
}

/// The supervisor of threads on another computer: a thread there is seen working, then out of
/// work long enough to report a finished turn, then waiting on a question, then closed; and while
/// its computer is not connected it is left alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_thread_on_another_computer_reports_its_turns_to_the_coordinator_here() {
    use super::coordinator_remote_runtime::{tick, RemoteReport, RemoteSupervisorMemory};

    let _serial = crate::connected_computers::tests::serial();
    let (_remote_dir, remote) = temp_state("S5t");
    let (_local_dir, local) = temp_state("S6t");
    let remote_url = serve(remote.clone()).await;
    let thread = agent_session(&remote, json!({ "activity": "working" }));
    let coordinator = agent_session(&local, json!({ "activity": "idle" }));
    {
        let db = crate::storage::open_gxserver_database(&local.paths).expect("open db");
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, createdAt, updatedAt) VALUES (?1, ?2, 'x', 'x')",
            rusqlite::params![coordinator.0, coordinator.1],
        )
        .expect("coordinator row");
    }
    let linked = route_http(
        local.clone(),
        rpc_request(
            "/api/linkRemoteCoordinatorThread",
            &local.auth_token,
            json!({ "params": {
                "coordinatorProjectId": coordinator.0, "coordinatorSessionId": coordinator.1,
                "serverId": "S5t", "projectId": thread.0, "sessionId": thread.1,
                "task": "Build it", "title": "Build it there",
            }}),
        ),
        "link".to_string(),
    )
    .await;
    assert_eq!(linked.response.status(), StatusCode::OK);
    assert_eq!(
        response_json(linked.response).await["result"]["globalRef"],
        format!("S5t:{}:{}", thread.0, thread.1)
    );
    let key = ("S5t".to_string(), thread.0.clone(), thread.1.clone());
    let remote_grant = grant(&remote, "S6t", true, false).await.expect("a token");
    let memory = Mutex::new(RemoteSupervisorMemory::default());
    let pass = |local: Arc<AppState>, memory: &Mutex<RemoteSupervisorMemory>| {
        let reports = tick(&local, memory);
        let kinds: Vec<_> = reports
            .iter()
            .map(|report| format!("{:?}", report.kind))
            .collect();
        // A report in flight is settled by delivery; the test settles it by hand.
        memory.lock().unwrap().in_flight.clear();
        kinds
    };

    // Not connected: nothing is judged.
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert!(kinds.is_empty());

    register(
        &local,
        json!({ "serverId": "S5t", "name": "Omarchy", "baseUrl": remote_url, "token": remote_grant }),
    )
    .await;
    let read = |local: &Arc<AppState>| {
        let db = crate::storage::open_gxserver_database(&local.paths).expect("open db");
        crate::coordinators::read_remote_thread(&db, &key)
            .unwrap()
            .unwrap()
    };

    // Working: seen, no report.
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert!(kinds.is_empty(), "{kinds:?}");
    let seen = read(&local);
    assert!(seen.observed_working);
    assert_eq!(seen.last_state.as_deref(), Some("working"));

    // Out of work: a finished turn only after the stability window.
    set_activity(
        &remote,
        &thread,
        json!({ "activity": "attention", "attentionSource": "turnComplete" }),
    );
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert!(kinds.is_empty(), "{kinds:?}");
    memory
        .lock()
        .unwrap()
        .not_working_since
        .insert(key.clone(), chrono::Utc::now().timestamp_millis() - 5_000);
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert_eq!(kinds, vec![format!("{:?}", RemoteReport::Finished)]);

    // Its computer turned Agent access off: left alone, as when it is away.
    register(
        &local,
        json!({ "serverId": "S5t", "name": "Omarchy", "baseUrl": remote_url, "token": remote_grant, "agentAccess": false }),
    )
    .await;
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert!(kinds.is_empty(), "{kinds:?}");
    assert_eq!(read(&local).last_state.as_deref(), Some("unreachable"));
    register(
        &local,
        json!({ "serverId": "S5t", "name": "Omarchy", "baseUrl": remote_url, "token": remote_grant }),
    )
    .await;

    // A question.
    {
        let db = crate::storage::open_gxserver_database(&remote.paths).expect("open db");
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionChatAsyncQuestionIds', json('[\"q1\"]')) WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![thread.0, thread.1],
        )
        .expect("question");
    }
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert_eq!(kinds, vec![format!("{:?}", RemoteReport::Waiting)]);

    // Closed on its computer.
    {
        let db = crate::storage::open_gxserver_database(&remote.paths).expect("open db");
        db.execute(
            "DELETE FROM sessions WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![thread.0, thread.1],
        )
        .expect("close");
    }
    let local_for_pass = local.clone();
    let kinds = tokio::task::block_in_place(|| pass(local_for_pass, &memory));
    assert_eq!(kinds, vec![format!("{:?}", RemoteReport::Closed)]);

    // The coordinator's presentation names the thread for the sidebar.
    let snapshot = route_http(
        local.clone(),
        rpc_request(
            "/api/readPresentationSnapshot",
            &local.auth_token,
            json!({ "params": {} }),
        ),
        "snapshot".to_string(),
    )
    .await;
    let snapshot = response_json(snapshot.response).await;
    let coordinator_row = snapshot["result"]["snapshot"]["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|session| session["sessionId"] == coordinator.1.as_str())
        .cloned()
        .expect("the coordinator row");
    assert_eq!(
        coordinator_row["coordinatorRemoteThreads"][0]["serverId"],
        "S5t"
    );
    // The phone's summary carries it through both whitelists, so its Unified list nests the thread
    // too (CDXC:Sidebar 2026-11-09 in gx-core unified_sidebar/tree.rs).
    let summary = crate::ghostex_cli::sessions::mobile_summary_for_session(
        &json!({ "projectId": coordinator.0, "sessionId": coordinator.1 }),
        &json!({ "projectId": coordinator.0 }),
        &coordinator_row,
    );
    assert_eq!(summary["coordinatorRemoteThreads"][0]["serverId"], "S5t");
    assert_eq!(
        summary["coordinatorRemoteThreads"][0]["sessionId"],
        thread.1.as_str()
    );
    crate::connected_computers::tests::reset();
}

/// A turn that started and ended between two passes (never seen working) is still noticed: the
/// row's activity time moved past the last report. Once its chat was read at that time it is not
/// read again, and a session left out of the snapshot but still running is not closed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_finished_between_two_passes_is_noticed_from_the_rows_activity_time() {
    use super::coordinator_remote_runtime::{tick, RemoteReport, RemoteSupervisorMemory};

    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_remote_dir, remote) = temp_state("S5m");
    let (_local_dir, local) = temp_state("S6m");
    let remote_url = serve(remote.clone()).await;
    let thread = agent_session(&remote, json!({ "activity": "idle" }));
    let coordinator = agent_session(&local, json!({ "activity": "idle" }));
    let db = crate::storage::open_gxserver_database(&local.paths).expect("open db");
    db.execute(
        "INSERT INTO coordinators (projectId, sessionId, createdAt, updatedAt) VALUES (?1, ?2, 'x', 'x')",
        rusqlite::params![coordinator.0, coordinator.1],
    )
    .expect("coordinator row");
    let key = ("S5m".to_string(), thread.0.clone(), thread.1.clone());
    crate::coordinators::link_remote_thread(&db, &key, &coordinator, "", "Quick one").unwrap();
    // Its last check covered the other computer's 09:00; the turn since then (10:00 on that
    // computer's clock) was never seen working. This computer's clock runs ahead: its last report
    // says 11:00, which a comparison with this clock would have taken as newer than the turn.
    let checked = chrono::DateTime::parse_from_rfc3339("2026-11-03T09:00:00.000Z")
        .unwrap()
        .timestamp_millis();
    db.execute(
        "UPDATE coordinator_remote_threads SET reportedAt = '2026-11-03T11:00:00.000Z', observedWorking = 0, checkedActivityMs = ?1",
        rusqlite::params![checked],
    )
    .unwrap();
    let remote_db = crate::storage::open_gxserver_database(&remote.paths).expect("open db");
    remote_db
        .execute(
            "UPDATE sessions SET lastActiveAt = '2026-11-03T10:00:00.000Z' WHERE projectId = ?1 AND sessionId = ?2",
            rusqlite::params![thread.0, thread.1],
        )
        .unwrap();
    let remote_grant = grant(&remote, "S6m", true, false).await.expect("a token");
    register(
        &local,
        json!({ "serverId": "S5m", "name": "Omarchy", "baseUrl": remote_url, "token": remote_grant }),
    )
    .await;
    let memory = Mutex::new(RemoteSupervisorMemory::default());
    let pass = |memory: &Mutex<RemoteSupervisorMemory>| {
        let local = local.clone();
        tokio::task::block_in_place(|| {
            let kinds: Vec<_> = tick(&local, memory)
                .iter()
                .map(|report| format!("{:?}", report.kind))
                .collect();
            memory.lock().unwrap().in_flight.clear();
            kinds
        })
    };
    assert!(
        pass(&memory).is_empty(),
        "still inside the stability window"
    );
    memory
        .lock()
        .unwrap()
        .not_working_since
        .insert(key.clone(), chrono::Utc::now().timestamp_millis() - 5_000);
    assert_eq!(pass(&memory), vec![format!("{:?}", RemoteReport::Finished)]);
    // Delivery covers that activity time, reported or not; the next passes leave it alone.
    let marker = chrono::DateTime::parse_from_rfc3339("2026-11-03T10:00:00.000Z")
        .unwrap()
        .timestamp_millis();
    crate::coordinators::record_remote_thread_checked(&db, &key, marker).unwrap();
    memory
        .lock()
        .unwrap()
        .not_working_since
        .insert(key.clone(), chrono::Utc::now().timestamp_millis() - 5_000);
    assert!(pass(&memory).is_empty());
    // A thread reported before it had a time of the other computer's gets one from that
    // computer's clock on the next pass, and is not reported for it.
    db.execute(
        "UPDATE coordinator_remote_threads SET checkedActivityMs = NULL",
        [],
    )
    .unwrap();
    memory
        .lock()
        .unwrap()
        .not_working_since
        .insert(key.clone(), chrono::Utc::now().timestamp_millis() - 5_000);
    assert!(pass(&memory).is_empty());
    let baseline = crate::coordinators::read_remote_thread(&db, &key)
        .unwrap()
        .unwrap()
        .checked_activity_ms;
    assert_eq!(baseline, Some(marker));
    crate::connected_computers::tests::reset();
}

/// Through the endpoints the desktop apps call: this computer's app turns a computer off; the
/// other computer's app keeps renewing ("on") and gets nothing until this app turns it on again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_other_computers_renewals_cannot_undo_this_computers_off_switch() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, state) = temp_state("S6d");
    let token = state.auth_token.clone();
    let other = |rotate: bool| json!({ "serverId": "S5d", "name": "Omarchy", "rotate": rotate });
    let (_, issued) = post(&state, "/api/issueComputerGrant", &token, other(false)).await;
    let first = issued["result"]["peerToken"]
        .as_str()
        .expect("a token")
        .to_string();
    // This computer's app: off.
    let (status, _) = post(
        &state,
        "/api/revokeComputerGrant",
        &token,
        json!({ "serverId": "S5d", "deny": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, registered) = post(
        &state,
        "/api/registerConnectedComputer",
        &token,
        json!({ "serverId": "S5d", "name": "Omarchy", "agentAccess": false, "owner": true }),
    )
    .await;
    assert_eq!(registered["result"]["agentAccess"], false);
    // The other computer's app, a minute later: asks for a token and registers itself on.
    for rotate in [false, true] {
        let (_, issued) = post(&state, "/api/issueComputerGrant", &token, other(rotate)).await;
        assert_eq!(issued["result"]["denied"], true);
        assert!(issued["result"]["peerToken"].is_null());
    }
    let (_, registered) = post(
        &state,
        "/api/registerConnectedComputer",
        &token,
        json!({ "serverId": "S5d", "name": "Omarchy", "direction": "inbound",
                "baseUrl": "http://127.0.0.1:58800", "token": "gxpeer_from_there", "agentAccess": true }),
    )
    .await;
    assert_eq!(registered["result"]["agentAccess"], false, "it stays off");
    let (status, _) = post(&state, "/api/listProjects", &first, json!({})).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    // This computer's app: on again. The other computer is served again.
    let (_, issued) = post(
        &state,
        "/api/issueComputerGrant",
        &token,
        json!({ "serverId": "S5d", "name": "Omarchy", "owner": true }),
    )
    .await;
    assert!(issued["result"]["peerToken"].is_string());
    let (_, issued) = post(&state, "/api/issueComputerGrant", &token, other(false)).await;
    assert_eq!(issued["result"]["denied"], false);
    assert!(issued["result"]["peerToken"].is_string());
    crate::connected_computers::tests::reset();
}

/// A snapshot read for named sessions (`onlySessions`, what a remote coordinator asks for its
/// threads) holds exactly the rows the whole snapshot holds for them, and nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_snapshot_for_named_sessions_holds_their_rows_as_the_whole_snapshot_does() {
    let (_dir, state) = temp_state("S7o");
    let first = agent_session(&state, json!({ "activity": "working" }));
    let second = agent_session(&state, json!({ "activity": "idle" }));
    let third = agent_session(&state, json!({ "activity": "idle" }));
    let read = |params: Value| {
        let state = state.clone();
        async move {
            let response = route_http(
                state.clone(),
                rpc_request(
                    "/api/readPresentationSnapshot",
                    &state.auth_token,
                    json!({ "params": params }),
                ),
                "snapshot".to_string(),
            )
            .await;
            response_json(response.response).await["result"]["snapshot"].clone()
        }
    };
    let whole_snapshot = read(json!({})).await;
    let whole = whole_snapshot["sessions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let named_snapshot = read(json!({ "onlySessions": [
        { "projectId": third.0, "sessionId": third.1 },
        { "projectId": first.0, "sessionId": first.1 },
        { "projectId": "Pnone", "sessionId": "Gnone" },
    ] }))
    .await;
    let named = named_snapshot["sessions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    // What does not follow sessions (projects, workspace groups, collections, Spaces) is whole.
    for part in [
        "projects",
        "workspaceGroups",
        "sidebarProjectCollections",
        "sidebarSpaces",
    ] {
        assert_eq!(named_snapshot[part], whole_snapshot[part], "{part}");
    }
    // The rows keep the whole snapshot's order, whatever order they were asked in.
    let order = |rows: &[Value]| {
        rows.iter()
            .filter(|row| row["sessionId"] != second.1.as_str())
            .map(|row| row["sessionId"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&named), order(&whole));
    let row = |rows: &[Value], key: &(String, String)| {
        rows.iter()
            .find(|row| row["projectId"] == key.0.as_str() && row["sessionId"] == key.1.as_str())
            .cloned()
    };
    assert_eq!(named.len(), 2, "{named:?}");
    for key in [&first, &third] {
        let expected = row(&whole, key).expect("in the whole snapshot");
        let found = row(&named, key).expect("in the named snapshot");
        assert_eq!(found, expected);
    }
    assert!(row(&named, &second).is_none());
}

/// The desktop builds its extension context from the sessions its live store holds (typed
/// `PresentationSession` rows) instead of fetching the snapshot again
/// (apps/desktop/src/app/extensions/snapshot.rs). Every field that reads, as the snapshot sends it,
/// survives the typed row unchanged.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_fields_the_extension_context_reads_survive_the_typed_store_row() {
    let (_dir, state) = temp_state("S8x");
    agent_session(&state, json!({ "activity": "working" }));
    agent_session(&state, json!({ "activity": "idle" }));
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/readPresentationSnapshot",
            &state.auth_token,
            json!({ "params": {} }),
        ),
        "snapshot".to_string(),
    )
    .await;
    let sessions = response_json(response.response).await["result"]["snapshot"]["sessions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(sessions.len() >= 2);
    for session in sessions {
        let typed: ghostex_gx_protocol::PresentationSession =
            serde_json::from_value(session.clone()).expect("a typed row");
        let round_trip = serde_json::to_value(&typed).expect("serialize");
        for field in [
            "sessionId",
            "projectId",
            "displayTitle",
            "primaryTitle",
            "alias",
            "terminalTitle",
            "sessionPersistenceProvider",
            "sessionPersistenceName",
            "remoteMachine",
            "remoteMachineName",
            "sessionRoutingId",
            "sessionKind",
            "kind",
            "lifecycleState",
            "status",
            "activityLabel",
            "activity",
            "agentIcon",
            "agentSessionId",
            "detail",
            "lastInteractionAt",
        ] {
            let text = |value: &Value| value.get(field).and_then(Value::as_str).map(str::to_string);
            assert_eq!(text(&round_trip), text(&session), "{field}");
        }
    }
}

/// What the desktop's live store holds for a machine (`PresentationSnapshot`, typed) carries the
/// snapshot's sessions and projects whole, so the app's readers can take them from the store.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_snapshot_survives_the_typed_store_whole() {
    let (_dir, state) = temp_state("S9w");
    agent_session(&state, json!({ "activity": "working" }));
    agent_session(&state, json!({ "activity": "idle" }));
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/readPresentationSnapshot",
            &state.auth_token,
            json!({ "params": {} }),
        ),
        "snapshot".to_string(),
    )
    .await;
    let snapshot = response_json(response.response).await["result"]["snapshot"].clone();
    let typed: ghostex_gx_protocol::PresentationSnapshot =
        serde_json::from_value(snapshot.clone()).expect("a typed snapshot");
    let round_trip = serde_json::to_value(&typed).expect("serialize");
    for list in ["sessions", "projects", "groups"] {
        let rows = |value: &Value| value[list].as_array().cloned().unwrap_or_default();
        let (before, after) = (rows(&snapshot), rows(&round_trip));
        assert_eq!(before.len(), after.len(), "{list}");
        for (before, after) in before.iter().zip(&after) {
            let missing: Vec<&String> = before
                .as_object()
                .unwrap()
                .iter()
                .filter(|(key, value)| !value.is_null() && after.get(key.as_str()) != Some(value))
                .map(|(key, _)| key)
                .collect();
            assert!(missing.is_empty(), "{list}: {missing:?}");
        }
    }
}

/// `ghostex coordinator promote <ref> --computer <name>`: the relay forwards the promote, and the
/// other computer records the coordinator and installs the orchestrator skill in its own agent
/// home, not this one's (CDXC:Coordinators 2026-11-07 in connected_computers/scope.rs).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_session_on_a_connected_computer_is_made_a_coordinator_there() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_remote_dir, remote) = temp_state("S5p");
    let (_local_dir, local) = temp_state("S6p");
    let remote_url = serve(remote.clone()).await;
    let token_for_local = grant(&remote, "S6p", true, false).await.expect("a token");
    let (status, _) = post(
        &local,
        "/api/registerConnectedComputer",
        &local.auth_token.clone(),
        json!({ "serverId": "S5p", "name": "Mac mini", "baseUrl": remote_url, "token": token_for_local }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (project_id, session_id) = agent_session(&remote, json!({ "activity": "idle" }));

    let (status, promoted) = post(
        &local,
        "/api/computers/S5p/relay/api/promoteCoordinator",
        &local.auth_token.clone(),
        json!({ "projectId": project_id, "sessionId": session_id, "goal": "Ship it" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{promoted}");
    let result = &promoted["result"];
    assert_eq!(result["ok"], true, "{promoted}");
    assert!(
        result["globalRef"].as_str().unwrap().starts_with("S5p:"),
        "{promoted}"
    );

    let db = crate::storage::open_gxserver_database(&remote.paths).expect("open db");
    let recorded: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM coordinators WHERE projectId = ?1 AND sessionId = ?2",
            [&project_id, &session_id],
            |row| row.get(0),
        )
        .expect("count coordinators");
    assert_eq!(recorded, 1, "the other computer keeps the coordinator");
    let skill = |state: &Arc<AppState>| {
        state
            .paths
            .agent_config_home_dir()
            .join(crate::agent_skills::CANONICAL_AGENT_SKILLS_DIR)
            .join("ghostex-coordinator")
            .join("SKILL.md")
    };
    // The coordinator skill is retired for CLI help (CDXC:AgentSkills 2026-11-20, Q4262): a
    // promoted coordinator reads `ghostex coordinator guide`, so neither computer installs it.
    assert!(
        !skill(&remote).is_file(),
        "not installed on the other computer"
    );
    assert!(!skill(&local).is_file(), "not on this one");
}

/// Only the desktop app (the owner session or the token file) may issue, register, unregister or
/// revoke a connected computer's grant: an agent's session token and a paired phone are refused
/// for any server id (Fable's review of 809e881f4).
#[tokio::test]
async fn only_the_desktop_app_changes_connected_computers() {
    let _serial = crate::connected_computers::tests::serial();
    let (_temp, state) = temp_state("S1a");
    let session =
        state
            .security
            .session_tokens
            .mint_session("P1", "G1", crate::security::SessionRole::Agent);
    let phone = crate::auth::mint_device_api_token();
    state
        .device_api_tokens
        .replace([crate::auth::hash_device_api_token(&phone)]);
    let owner = state.security.session_tokens.mint_owner("test-desktop");
    for path in [
        "/api/issueComputerGrant",
        "/api/registerConnectedComputer",
        "/api/unregisterConnectedComputer",
        "/api/revokeComputerGrant",
    ] {
        for token in [&session, &phone] {
            let (status, body) = post(
                &state,
                path,
                token,
                json!({ "serverId": "S9q", "name": "Made up" }),
            )
            .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
            assert!(body["result"]["peerToken"].is_null(), "{path}: {body}");
        }
    }
    let (status, body) = post(
        &state,
        "/api/issueComputerGrant",
        &owner,
        json!({ "serverId": "S9q", "name": "Made up" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(crate::connected_computers::owner_issued("S9q"));
    crate::connected_computers::revoke_grant("S9q", false, std::time::Duration::from_secs(60));
}

/// A connected computer's `userSend` counts only with the header an up-to-date relay sets; an
/// older sending computer passes bodies on as they came, so without it the mark is dropped.
#[test]
fn a_peers_user_send_needs_the_relays_header() {
    let peer = crate::security::Principal::Peer {
        server_id: "S2b".into(),
        name: "Laptop".into(),
    };
    let body = || json!({ "params": { "text": "see #M1", "userSend": true } });
    let mut headers = axum::http::HeaderMap::new();
    let mut without = body();
    super::route_http::drop_unrelayed_user_send(&peer, &headers, &mut without);
    assert!(without["params"].get("userSend").is_none());
    headers.insert(
        crate::session_chat_send::sender_mark::RELAYED_USER_SEND_HEADER,
        axum::http::HeaderValue::from_static("1"),
    );
    let mut with = body();
    super::route_http::drop_unrelayed_user_send(&peer, &headers, &mut with);
    assert_eq!(with["params"]["userSend"], true);
}

fn rpc_request_with_owner_header(
    path: &str,
    auth_token: &str,
    owner_session: Option<&str>,
    body: Value,
) -> Request<Body> {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::AUTHORIZATION, format!("Bearer {auth_token}"))
        .header(
            crate::constants::GXSERVER_PROTOCOL_HEADER,
            GXSERVER_PROTOCOL_VERSION.to_string(),
        )
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(owner) = owner_session {
        builder = builder.header("x-ghostex-owner-session", owner);
    }
    builder
        .body(Body::from(body.to_string()))
        .expect("rpc request")
}

pub(super) async fn post_with_owner_header(
    state: &Arc<AppState>,
    path: &str,
    auth_token: &str,
    owner_session: Option<&str>,
    params: Value,
) -> (StatusCode, Value) {
    let routed = route_http(
        state.clone(),
        rpc_request_with_owner_header(path, auth_token, owner_session, json!({ "params": params })),
        "test".to_string(),
    )
    .await;
    let status = routed.response.status();
    (status, response_json(routed.response).await)
}

#[tokio::test]
async fn h1_door_only_session_cannot_prepare_create_or_open_pair() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, state) = temp_state("Sh1a");
    let door = state
        .security
        .session_tokens
        .mint_door("dev-door", u64::MAX, 0);
    // Confirm `door` is door-only (cannot list sessions).
    let (ls_status, _) = post(&state, "/api/listSessions", &door, json!({})).await;
    assert_eq!(ls_status, StatusCode::UNAUTHORIZED);

    // Door-only session alone must be rejected with 401 on prepare, allow, access, and list.
    for action in [
        json!({"version":1,"action":"prepare","expected":"Sh1a"}),
        json!({"version":1,"action":"list"}),
        json!({"version":1,"action":"allow","expected":"Sh1a","id":vec![1u8;32],"entry":{}}),
        json!({"version":1,"action":"access","expected":"Sh1a","id":vec![1u8;32],"enabled":true}),
    ] {
        let (status, body) = post(
            &state,
            crate::connected_computers::pairs::ENDPOINT,
            &door,
            action.clone(),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "door-only session must not access pair endpoint for {action}: {body}"
        );
    }

    // Token file alone (LocalAgent) must still be refused with 403.
    let (status, _) = post(
        &state,
        crate::connected_computers::pairs::ENDPOINT,
        &state.auth_token,
        json!({"version":1,"action":"prepare","expected":"Sh1a"}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Full owner sign-in (auth_token + active owner session header) succeeds on prepare.
    let (status, body) = post_with_owner_header(
        &state,
        crate::connected_computers::pairs::ENDPOINT,
        &state.auth_token,
        Some(&door),
        json!({"version":1,"action":"prepare","expected":"Sh1a"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "full owner sign-in should work: {body}"
    );

    // Full owner session (mint_owner) also succeeds on prepare.
    let full_owner = state.security.session_tokens.mint_owner("dev-full");
    let (status, body) = post(
        &state,
        crate::connected_computers::pairs::ENDPOINT,
        &full_owner,
        json!({"version":1,"action":"prepare","expected":"Sh1a"}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "full owner session should work: {body}"
    );
}

#[tokio::test]
async fn h1_main_requires_both_endpoints_saved_with_known_identity() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, hub) = temp_state("Sh1m");
    let owner = hub.security.session_tokens.mint_owner("dev-main");

    let (status, prepared) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh1m"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let hub_addr: std::net::SocketAddr = prepared["result"]["end"]["address"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let id = prepared["result"]["nonce"].clone();
    let end_a = ghostex_pair_route::Identity::new(
        "Sh1ea".into(),
        "EndA".into(),
        std::net::SocketAddr::new(hub_addr.ip(), 55101),
    )
    .unwrap();
    let end_b = ghostex_pair_route::Identity::new(
        "Sh1eb".into(),
        "EndB".into(),
        std::net::SocketAddr::new(hub_addr.ip(), 55102),
    )
    .unwrap();
    let make_entry = |id_val: &Value| {
        json!({
            "pair": {
                "id": id_val,
                "ends": [end_a.public, end_b.public],
                "hub": hub_addr,
            },
            "hub_id": "Sh1m",
            "hub_name": "MainPC",
            "enabled": false,
        })
    };

    // Case 1: Neither endpoint is saved on Main -> MUST be refused.
    let (status, body) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh1m","id":id,"entry":make_entry(&id)}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "unsaved endpoints must be refused on main: {body}"
    );

    // Prepare again for Case 2: Only one endpoint saved & registered.
    let settings_path = crate::shared_settings_file::shared_settings_path(&hub.paths);
    std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [
                {"id": "remote-a", "name": "EndA"},
                {"id": "remote-b", "name": "EndB"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    register(
        &hub,
        json!({
            "serverId": "Sh1ea",
            "machineId": "remote-a",
            "name": "EndA",
            "baseUrl": "http://127.0.0.1:58801",
            "token": "tok-a",
            "direction": "outbound",
            "owner": true,
            "agentAccess": true
        }),
    )
    .await;
    let (_, prepared) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh1m"}),
    )
    .await;
    let id = prepared["result"]["nonce"].clone();
    let (status, body) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh1m","id":id,"entry":make_entry(&id)}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "second endpoint not known with its identity must be refused: {body}"
    );

    // Case 3: Both registered, but computer-first-server-ids.json pins remote-b to a different serverId.
    register(
        &hub,
        json!({
            "serverId": "Sh1eb",
            "machineId": "remote-b",
            "name": "EndB",
            "baseUrl": "http://127.0.0.1:58802",
            "token": "tok-b",
            "direction": "outbound",
            "owner": true,
            "agentAccess": true
        }),
    )
    .await;
    let first_ids_path = hub
        .paths
        .app_state_dir
        .join("computer-first-server-ids.json");
    std::fs::create_dir_all(first_ids_path.parent().unwrap()).unwrap();
    std::fs::write(
        &first_ids_path,
        serde_json::to_vec(&json!({
            "remote-a": {"serverId": "Sh1ea", "name": "EndA"},
            "remote-b": {"serverId": "Sother9", "name": "EndB"}
        }))
        .unwrap(),
    )
    .unwrap();
    let (_, prepared) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh1m"}),
    )
    .await;
    let id = prepared["result"]["nonce"].clone();
    let (status, body) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh1m","id":id,"entry":make_entry(&id)}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "mismatched pinned serverId must be refused: {body}"
    );

    // Case 4: Both saved in remoteMachines, registered outbound, and known identities match -> succeeds.
    std::fs::write(
        &first_ids_path,
        serde_json::to_vec(&json!({
            "remote-a": {"serverId": "Sh1ea", "name": "EndA"},
            "remote-b": {"serverId": "Sh1eb", "name": "EndB"}
        }))
        .unwrap(),
    )
    .unwrap();
    let (_, prepared) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh1m"}),
    )
    .await;
    let id = prepared["result"]["nonce"].clone();
    let (status, body) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh1m","id":id,"entry":make_entry(&id)}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "both saved with known identities should succeed: {body}"
    );
}

#[tokio::test]
async fn h1_creating_or_opening_a_pair_notifies_the_owner() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, end_state) = temp_state("Sh1n");
    let owner = end_state.security.session_tokens.mint_owner("dev-notify");

    let (status, prepared) = post(
        &end_state,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh1n"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let my_end = prepared["result"]["end"].clone();
    let my_addr: std::net::SocketAddr = my_end["address"].as_str().unwrap().parse().unwrap();
    let other = ghostex_pair_route::Identity::new(
        "Sh1peer".into(),
        "OtherMac".into(),
        std::net::SocketAddr::new(my_addr.ip(), 55111),
    )
    .unwrap();
    let id = prepared["result"]["nonce"].clone();
    let entry = json!({
        "pair": {
            "id": id,
            "ends": [my_end, other.public],
            "hub": std::net::SocketAddr::new(my_addr.ip(), 55112),
        },
        "hub_id": "Sh1hub",
        "hub_name": "MainPC",
        "enabled": false,
    });

    let before_seq = crate::audit::live_log()
        .read_recent(1)
        .first()
        .map(|e| e.seq)
        .unwrap_or(0);

    let (status, body) = post(
        &end_state,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh1n","id":id,"entry":entry}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = post(
        &end_state,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"access","expected":"Sh1n","id":id,"enabled":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = post(
        &end_state,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"access","expected":"Sh1n","id":id,"enabled":false}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let new_entries: Vec<_> = crate::audit::live_log()
        .read_recent(20)
        .into_iter()
        .filter(|e| e.seq > before_seq)
        .collect();
    let created = new_entries
        .iter()
        .find(|e| e.action == "computers.pairCreate")
        .expect("allow must log computers.pairCreate");
    assert!(
        crate::audit::notifies(created, &[]),
        "creating a pair must notify the owner: {created:?}"
    );
    assert_eq!(created.actor.kind, "owner");
    assert!(
        created.target.as_deref().unwrap_or("").contains("Sh1peer"),
        "create target should name paired computer: {created:?}"
    );

    let opened = new_entries
        .iter()
        .find(|e| e.action == "computers.pairOpen")
        .expect("turning agent access on must log computers.pairOpen");
    assert!(
        crate::audit::notifies(opened, &[]),
        "opening a pair must notify the owner: {opened:?}"
    );
    assert_eq!(opened.actor.kind, "owner");

    let closed = new_entries
        .iter()
        .find(|e| e.action == "computers.pairClose")
        .expect("turning agent access off must log computers.pairClose");
    assert!(
        !crate::audit::notifies(closed, &[]),
        "closing a pair should stay quiet in the security log"
    );
}

#[tokio::test]
async fn h2_removing_endpoint_on_main_ends_hub_relay_and_retires_pair() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, hub) = temp_state("Sh2m");
    let owner = hub.security.session_tokens.mint_owner("dev-h2");

    let settings_path = crate::shared_settings_file::shared_settings_path(&hub.paths);
    std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [
                {"id": "remote-h2a", "name": "EndA"},
                {"id": "remote-h2b", "name": "EndB"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    for (sid, mid, port) in [("Sh2a", "remote-h2a", 58811), ("Sh2b", "remote-h2b", 58812)] {
        register(
            &hub,
            json!({
                "serverId": sid,
                "machineId": mid,
                "name": sid,
                "baseUrl": format!("http://127.0.0.1:{port}"),
                "token": format!("tok-{sid}"),
                "direction": "outbound",
                "owner": true,
                "agentAccess": true
            }),
        )
        .await;
    }

    let (status, prepared) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh2m"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let hub_addr: std::net::SocketAddr = prepared["result"]["end"]["address"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let id = prepared["result"]["nonce"].clone();
    let end_a = ghostex_pair_route::Identity::new(
        "Sh2a".into(),
        "EndA".into(),
        std::net::SocketAddr::new(hub_addr.ip(), 55201),
    )
    .unwrap();
    let end_b = ghostex_pair_route::Identity::new(
        "Sh2b".into(),
        "EndB".into(),
        std::net::SocketAddr::new(hub_addr.ip(), 55202),
    )
    .unwrap();
    let entry = json!({
        "pair": {"id": id, "ends": [end_a.public, end_b.public], "hub": hub_addr},
        "hub_id": "Sh2m",
        "hub_name": "MainPC",
        "enabled": false,
    });
    let (status, body) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh2m","id":id,"entry":entry}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Remove EndA from the saved computers and unregister it on Main.
    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [{"id": "remote-h2b", "name": "EndB"}]
        }))
        .unwrap(),
    )
    .unwrap();
    let (status, _) = post(
        &hub,
        "/api/unregisterConnectedComputer",
        &hub.auth_token,
        json!({"serverId": "Sh2a", "removed": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, listed) = post(
        &hub,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(
        listed["result"]["pairs"].as_array().unwrap().is_empty(),
        "removing endpoint A on Main must remove Hub relay entry: {listed}"
    );
    assert_eq!(
        listed["result"]["pendingRemovals"],
        json!([{"id":id,"servers":["Sh2a","Sh2b"]}])
    );
}

#[tokio::test]
async fn h3_removing_paired_main_via_remove_paired_device_disables_backup() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, end_a) = temp_state("Sh3a");
    let owner = end_a.security.session_tokens.mint_owner("dev-h3");

    // Seed a Connect-a-Computer paired_devices row representing MainPC (no server link pin, no api_token_hash).
    {
        let db = crate::storage::open_gxserver_database(&end_a.paths).unwrap();
        let repo = crate::remote_access::RemotePairingRepository::new(&db);
        repo.insert_device(&crate::remote_access::RemotePairedDeviceRecord {
            id: "dev-main-h3".into(),
            name: "MainPC".into(),
            platform: "linux".into(),
            ssh_key_fingerprint: String::new(),
            tailcat_client_key: None,
            api_token_hash: None,
            paired_at: "2026-12-20T00:00:00Z".into(),
            last_seen_at: None,
            status: crate::remote_access::PairedDeviceStatus::Paired,
            device_key: None,
            api_token_expires_at: None,
            approver_key_id: None,
            legacy_key_line_removed: false,
        })
        .unwrap();
    }

    let (status, prepared) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh3a"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let my_end = prepared["result"]["end"].clone();
    let my_addr: std::net::SocketAddr = my_end["address"].as_str().unwrap().parse().unwrap();
    let other = ghostex_pair_route::Identity::new(
        "Sh3b".into(),
        "EndB".into(),
        std::net::SocketAddr::new(my_addr.ip(), 55302),
    )
    .unwrap();
    let id = prepared["result"]["nonce"].clone();
    let entry = json!({
        "pair": {
            "id": id,
            "ends": [my_end, other.public],
            "hub": std::net::SocketAddr::new(my_addr.ip(), 55303),
        },
        "hub_id": "Sh3m",
        "hub_name": "MainPC",
        "enabled": false,
    });
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh3a","id":id,"entry":entry}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Remove MainPC's pairing (/api/removePairedDevice).
    let (status, body) = post(
        &end_a,
        "/api/removePairedDevice",
        &owner,
        json!({"deviceId": "dev-main-h3"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, listed) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let rows = listed["result"]["pairs"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0]["backupRemoved"], true,
        "removing paired MainPC via /api/removePairedDevice must disable backup: {listed}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn h4_and_m4b_removal_revokes_peer_hub_copied_key_and_nonpair_peer() {
    use ghostex_pair_route::Handler;
    use std::sync::Mutex;
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, end_a) = temp_state("Sh4a");
    let owner = end_a.security.session_tokens.mint_owner("dev-h4");

    // Prepare endpoint A first so we know the local Tailscale IP to bind fake peer B & Hub H on.
    let (status, prepared) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh4a"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let end_a_pub: ghostex_pair_route::End =
        serde_json::from_value(prepared["result"]["end"].clone()).unwrap();
    let ts_ip = end_a_pub.address.ip();

    struct MockNode {
        connections: Arc<ghostex_pair_route::Connections>,
        pair: Mutex<Option<(ghostex_pair_route::Pair, ghostex_pair_route::Permit)>>,
    }
    impl ghostex_pair_route::Handler for MockNode {
        fn lookup(
            &self,
            id: &[u8; 32],
        ) -> Option<(ghostex_pair_route::Pair, ghostex_pair_route::Permit)> {
            let guard = self.pair.lock().unwrap();
            let (p, perm) = guard.as_ref()?;
            (p.id == *id).then(|| (p.clone(), perm.clone()))
        }
        fn handle(
            &self,
            _id: &[u8; 32],
            _sender: &str,
            request: Vec<u8>,
        ) -> anyhow::Result<Vec<u8>> {
            Ok(request)
        }
        fn revoke(
            &self,
            id: &[u8; 32],
            _sender: &str,
            kind: ghostex_pair_route::RevokeKind,
        ) -> anyhow::Result<()> {
            let mut guard = self.pair.lock().unwrap();
            if let Some((p, perm)) = guard.as_mut() {
                if p.id == *id {
                    match (kind, perm) {
                        (ghostex_pair_route::RevokeKind::Pair, _)
                        | (
                            ghostex_pair_route::RevokeKind::Backup,
                            ghostex_pair_route::Permit::Hub,
                        ) => {
                            *guard = None;
                            self.connections.close_pair(id);
                        }
                        (
                            ghostex_pair_route::RevokeKind::Backup,
                            ghostex_pair_route::Permit::Endpoint { backup, .. },
                        ) => {
                            *backup = false;
                        }
                    }
                }
            }
            Ok(())
        }
    }

    let b_listener = std::net::TcpListener::bind((ts_ip, 0)).unwrap();
    let b_addr = b_listener.local_addr().unwrap();
    let h_listener = std::net::TcpListener::bind((ts_ip, 0)).unwrap();
    let h_addr = h_listener.local_addr().unwrap();
    let end_b = ghostex_pair_route::Identity::new("Sh4b".into(), "EndB".into(), b_addr).unwrap();
    let pid: [u8; 32] = serde_json::from_value(prepared["result"]["nonce"].clone()).unwrap();
    let pair = ghostex_pair_route::Pair {
        id: pid,
        ends: [end_a_pub.clone(), end_b.public.clone()],
        hub: h_addr,
    };
    let b_node = Arc::new(MockNode {
        connections: Arc::default(),
        pair: Mutex::new(Some((
            pair.clone(),
            ghostex_pair_route::Permit::Endpoint {
                me: end_b.clone(),
                enabled: true,
                backup: true,
            },
        ))),
    });
    let h_node = Arc::new(MockNode {
        connections: Arc::default(),
        pair: Mutex::new(Some((pair.clone(), ghostex_pair_route::Permit::Hub))),
    });
    let b_clone = b_node.clone();
    std::thread::spawn(move || {
        let _ = ghostex_pair_route::listen_with_connections(
            b_listener,
            b_clone.clone(),
            b_clone.connections.clone(),
        );
    });
    let h_clone = h_node.clone();
    std::thread::spawn(move || {
        let _ = ghostex_pair_route::listen_with_connections(
            h_listener,
            h_clone.clone(),
            h_clone.connections.clone(),
        );
    });

    let entry = json!({
        "pair": pair,
        "hub_id": "Sh4m",
        "hub_name": "MainPC",
        "enabled": false,
    });
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"allow","expected":"Sh4a","id":pid,"entry":entry}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Save a copy of A's local identity before removal (copied-identity test).
    let store_path = end_a
        .paths
        .root_dir
        .join("pairing")
        .join("approved-pairs.json");
    let copied_store: Value = serde_json::from_slice(&std::fs::read(&store_path).unwrap()).unwrap();
    let copied_id: ghostex_pair_route::Identity =
        serde_json::from_value(copied_store["entries"][0]["local"].clone()).unwrap();

    // First test M4b: removeBackup on A must disable backup on B AND remove Hub's relay entry.
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"removeBackup","expected":"Sh4a","id":pid}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["peerNotified"], true, "{body}");
    assert_eq!(body["result"]["hubNotified"], true, "{body}");
    assert!(
        matches!(
            b_node.lookup(&pid),
            Some((
                _,
                ghostex_pair_route::Permit::Endpoint { backup: false, .. }
            ))
        ),
        "removeBackup on A must disable backup on B too"
    );
    assert!(
        h_node.lookup(&pid).is_none(),
        "removeBackup on A must remove relay entry on Hub too"
    );

    // P4: Hub has already retired this id. A second revoke to it would
    // necessarily fail and give a false offline warning.
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"remove","expected":"Sh4a","id":pid}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["peerNotified"], true, "{body}");
    assert_eq!(body["result"]["hubNotified"], true, "{body}");
    assert!(
        b_node.lookup(&pid).is_none(),
        "remove on A must revoke pair on B"
    );
    assert!(
        h_node.lookup(&pid).is_none(),
        "remove on A must revoke pair on Hub"
    );
    assert!(
        ghostex_pair_route::exchange(
            &pair,
            &copied_id,
            b"stolen-direct",
            false,
            &ghostex_pair_route::Recorded
        )
        .is_err(),
        "copied identity must fail direct after remove on A"
    );
    let mut backup_only_pair = pair.clone();
    backup_only_pair.ends[1].address.set_port(0);
    assert!(
        ghostex_pair_route::exchange(
            &backup_only_pair,
            &copied_id,
            b"stolen-backup",
            true,
            &ghostex_pair_route::Recorded
        )
        .is_err(),
        "copied identity must fail backup after remove on A"
    );

    // Finally test H4a: non-pair computer removal (/api/unregisterConnectedComputer with removed=true)
    // on Endpoint A must also remove the pair with Sh4b.
    let (_, prepared2) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh4a"}),
    )
    .await;
    let end_a_pub2: ghostex_pair_route::End =
        serde_json::from_value(prepared2["result"]["end"].clone()).unwrap();
    let pid2: [u8; 32] = serde_json::from_value(prepared2["result"]["nonce"].clone()).unwrap();
    let pair2 = ghostex_pair_route::Pair {
        id: pid2,
        ends: [end_a_pub2, end_b.public.clone()],
        hub: h_addr,
    };
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({
            "version": 1,
            "action": "allow",
            "expected": "Sh4a",
            "id": pid2,
            "entry": {"pair": pair2, "hub_id": "Sh4m", "hub_name": "MainPC", "enabled": false}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    *h_node.pair.lock().unwrap() = Some((pair2.clone(), ghostex_pair_route::Permit::Hub));
    let (status, _) = post(
        &end_a,
        "/api/unregisterConnectedComputer",
        &end_a.auth_token,
        json!({"serverId": "Sh4b", "removed": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        h_node.lookup(&pid2).is_none(),
        "a live backup must still be revoked"
    );
    let (_, listed) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"list"}),
    )
    .await;
    assert!(
        listed["result"]["pairs"].as_array().unwrap().is_empty(),
        "removing peer B on Endpoint A must also remove the approved pair: {listed}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn h5_disk_agent_access_off_and_server_links_access_off_block_pair_even_without_memory_lease()
{
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, end_a) = temp_state("Sh5a");
    let owner = end_a.security.session_tokens.mint_owner("dev-h5");

    // Seed saved computer on disk with agentAccess=false mapped via computer-first-server-ids.json,
    // WITHOUT registering Sh5b in the in-memory 180s registry (desktop closed / lease expired).
    let settings_path = crate::shared_settings_file::shared_settings_path(&end_a.paths);
    std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [
                {"id": "remote-h5b", "name": "EndB", "agentAccess": false}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let first_ids_path = end_a
        .paths
        .app_state_dir
        .join("computer-first-server-ids.json");
    std::fs::create_dir_all(first_ids_path.parent().unwrap()).unwrap();
    std::fs::write(
        &first_ids_path,
        serde_json::to_vec(&json!({"remote-h5b": {"serverId": "Sh5b"}})).unwrap(),
    )
    .unwrap();

    let (status, prepared) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"prepare","expected":"Sh5a"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{prepared}");
    let end_a_pub: ghostex_pair_route::End =
        serde_json::from_value(prepared["result"]["end"].clone()).unwrap();
    let ts_ip = end_a_pub.address.ip();
    let end_b = ghostex_pair_route::Identity::new(
        "Sh5b".into(),
        "EndB".into(),
        std::net::SocketAddr::new(ts_ip, 55502),
    )
    .unwrap();
    let pid: [u8; 32] = serde_json::from_value(prepared["result"]["nonce"].clone()).unwrap();
    let pair = ghostex_pair_route::Pair {
        id: pid,
        ends: [end_a_pub.clone(), end_b.public.clone()],
        hub: std::net::SocketAddr::new(ts_ip, 55503),
    };
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({
            "version": 1,
            "action": "allow",
            "expected": "Sh5a",
            "id": pid,
            "entry": {"pair": pair, "hub_id": "Sh5m", "hub_name": "MainPC", "enabled": false}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // (a) Enabling the pair must be refused while saved computer agentAccess is false on disk.
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"access","expected":"Sh5a","id":pid,"enabled":true}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "disk agentAccess=false without memory lease must block enabling pair: {body}"
    );

    // (b) Turn agentAccess=true on disk, enable pair, then flip agentAccess=false on disk.
    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [
                {"id": "remote-h5b", "name": "EndB", "agentAccess": true}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let (status, body) = post(
        &end_a,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"access","expected":"Sh5a","id":pid,"enabled":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [
                {"id": "remote-h5b", "name": "EndB", "agentAccess": false}
            ]
        }))
        .unwrap(),
    )
    .unwrap();

    let (status, body) = post(
        &end_a,
        "/api/computers/Sh5b/relay/api/listSessions",
        &end_a.auth_token,
        json!({}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "disk agentAccess=false must block outbound pair relay at runtime: {body}"
    );
    assert_eq!(body["error"], "agentAccessOff", "{body}");

    let err =
        ghostex_pair_route::exchange(&pair, &end_b, b"{}", false, &ghostex_pair_route::Recorded)
            .expect_err("disk agentAccess=false must block incoming pair exchange");
    assert!(
        err.is::<ghostex_pair_route::AccessOff>(),
        "expected AccessOff on incoming exchange, got: {err:#}"
    );

    // (c) Restore saved machine agentAccess=true, then set server-links.json accessOff for Sh5b.
    std::fs::write(
        &settings_path,
        serde_json::to_vec(&json!({
            "remoteMachines": [
                {"id": "remote-h5b", "name": "EndB", "agentAccess": true}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    let links_path = end_a
        .paths
        .root_dir
        .join("security")
        .join("server-links.json");
    std::fs::create_dir_all(links_path.parent().unwrap()).unwrap();
    std::fs::write(
        &links_path,
        serde_json::to_vec(&json!({"accessOff": ["Sh5b"]})).unwrap(),
    )
    .unwrap();

    let (status, body) = post(
        &end_a,
        "/api/computers/Sh5b/relay/api/listSessions",
        &end_a.auth_token,
        json!({}),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "server-links accessOff on disk must block outbound pair relay at runtime: {body}"
    );
    assert_eq!(body["error"], "agentAccessOff", "{body}");

    let err =
        ghostex_pair_route::exchange(&pair, &end_b, b"{}", false, &ghostex_pair_route::Recorded)
            .expect_err("server-links accessOff on disk must block incoming pair exchange");
    assert!(
        err.is::<ghostex_pair_route::AccessOff>(),
        "expected AccessOff on incoming exchange with server-links accessOff, got: {err:#}"
    );
}

#[tokio::test]
async fn h5_corrupt_approved_pairs_file_fails_closed_on_restore() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, state) = temp_state("Sh5c");

    let pair_file = state
        .paths
        .root_dir
        .join("pairing")
        .join("approved-pairs.json");
    std::fs::create_dir_all(pair_file.parent().unwrap()).unwrap();
    std::fs::write(&pair_file, b"{corrupt approved pairs json").unwrap();

    crate::connected_computers::pairs::restore(&state.paths, "Sh5c");

    let token = crate::connected_computers::issue_grant(
        "S5leg",
        "Legacy",
        true,
        false,
        std::time::Duration::from_secs(60),
        true,
        true,
    )
    .unwrap()
    .expect("peer token");
    assert!(
        matches!(
            crate::connected_computers::authorize_peer_token(&token),
            Some(crate::connected_computers::PeerAuthorization::AccessOff { .. })
        ),
        "corrupt approved-pairs.json on restore must fail closed on peer token authorization"
    );

    register(
        &state,
        json!({
            "serverId": "S5leg",
            "name": "Legacy",
            "baseUrl": "http://127.0.0.1:58899",
            "token": "legacy-tok",
            "agentAccess": true
        }),
    )
    .await;
    let found = crate::connected_computers::find("S5leg").expect("registered");
    assert!(
        !found.agent_access && found.token().is_empty(),
        "corrupt approved-pairs.json on restore must fail closed on connected_computers::find"
    );
}

#[tokio::test]
async fn m3_list_returns_local_server_id_for_endpoint_controls() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, state) = temp_state("Sm3a");
    let owner = state.security.session_tokens.mint_owner("dev-m3");

    let (status, listed) = post(
        &state,
        crate::connected_computers::pairs::ENDPOINT,
        &owner,
        json!({"version":1,"action":"list"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(
        listed["result"]["serverId"], "Sm3a",
        "list must return local serverId so endpoint kill-switches work before deviceChecks completes: {listed}"
    );
}

#[tokio::test]
async fn l1_malformed_pair_request_returns_plain_error() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_dir, state) = temp_state("Sl1a");
    let owner = state.security.session_tokens.mint_owner("dev-l1");

    for payload in [
        json!({"version":1,"action":"remove","expected":"Sl1a","id":"not-a-32-byte-array"}),
        json!({"version":1,"action":"allow","expected":"Sl1a","id":vec![1u8;32],"entry":{"pair":"bad"}}),
    ] {
        let (status, body) = post(
            &state,
            crate::connected_computers::pairs::ENDPOINT,
            &owner,
            payload,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
        let msg = body["message"].as_str().unwrap_or_default();
        assert!(!msg.is_empty(), "{body}");
        for leaked in ["invalid type", "expected", "serde", "hub_id", "certificate"] {
            assert!(
                !msg.contains(leaked),
                "pair error must be plain user text without '{leaked}': {msg}"
            );
        }
    }
}

// Run in a separate process per participant, each using test_app_state_for's
// own temporary profile. No real device keys or desktop approvals are used.
#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
#[ignore = "three private test servers on a Tailnet"]
async fn private_pair_participant() {
    use crate::connected_computers::pairs;
    use std::io::{BufRead, Write};
    let server = std::env::var("GX_PAIR_TEST_ID").unwrap();
    let (_dir, state) = temp_state(&server);
    crate::server::peer_http::start_peer_listener(state.clone()).await;
    let owner_door = state
        .security
        .session_tokens
        .mint_door("test-owner", u64::MAX, 0);
    let (status, _) = post(
        &state,
        pairs::ENDPOINT,
        &owner_door,
        json!({"version":1,"action":"prepare","expected":server}),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = post(
        &state,
        pairs::ENDPOINT,
        &state.auth_token,
        json!({"version":1,"action":"prepare","expected":server}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut lines = std::io::stdin().lock().lines();
    println!("PRIVATE READY");
    std::io::stdout().flush().unwrap();
    while let Some(Ok(line)) = lines.next() {
        let mut params: Value = serde_json::from_str(&line).unwrap();
        params["version"] = json!(1);
        params["expected"] = json!(server);
        let result = match params["action"].as_str().unwrap() {
            "exit" => break,
            "save_endpoints" => {
                let ids: Vec<String> = params["servers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect();
                let machines: Vec<Value> = ids
                    .iter()
                    .enumerate()
                    .map(|(i, sid)| json!({"id": format!("remote-test-{i}"), "name": sid}))
                    .collect();
                let settings_path = crate::shared_settings_file::shared_settings_path(&state.paths);
                std::fs::create_dir_all(settings_path.parent().unwrap()).unwrap();
                std::fs::write(
                    &settings_path,
                    serde_json::to_vec(&json!({"remoteMachines": machines})).unwrap(),
                )
                .unwrap();
                for (i, sid) in ids.iter().enumerate() {
                    register(
                        &state,
                        json!({
                            "serverId": sid,
                            "machineId": format!("remote-test-{i}"),
                            "name": sid,
                            "baseUrl": format!("http://127.0.0.1:{}", 58900 + i),
                            "token": format!("tok-{sid}"),
                            "direction": "outbound",
                            "owner": true,
                            "agentAccess": true,
                        }),
                    )
                    .await;
                }
                json!({"saved": ids.len()})
            }
            "mixed" => {
                // Existing desktop registrations, including a queued send's lookup by
                // machine id, must never bypass an explicit off switch on the pair.
                let id = params["target"].as_str().unwrap();
                register(&state,json!({"serverId":id,"machineId":"private-test","name":"Existing","baseUrl":"http://127.0.0.1:1","token":"test-only","agentAccess":true})).await;
                let denied = pairs::legacy_blocked(id);
                crate::connected_computers::unregister(id);
                json!({"denied":denied})
            }
            "probe" => {
                pairs::block_test_direct(params["blocked"] == true);
                let id = params["target"].as_str().unwrap();
                let (status, body) = post(
                    &state,
                    &format!("/api/computers/{id}/relay/api/listSessions"),
                    &state.auth_token,
                    json!({"includeStopped":false,"slim":true}),
                )
                .await;
                json!({"status":status.as_u16(),"ok":body["ok"],"error":body["error"],"message":body["message"]})
            }
            // A project every participant has, with a coordinator the user makes main or not.
            "add_main" => {
                let db = crate::storage::open_gxserver_database(&state.paths).unwrap();
                let repository = crate::domain::DomainRepository::new(&db, &server);
                let folder = _dir.path().join("garden");
                std::fs::create_dir_all(&folder).unwrap();
                let origin = "git@github.com:example/garden.git";
                for args in [&["init", "-q"][..], &["remote", "add", "origin", origin]] {
                    let git = std::process::Command::new("git")
                        .arg("-C")
                        .arg(&folder)
                        .args(args)
                        .status();
                    assert!(git.unwrap().success());
                }
                let object = |value: Value| value.as_object().unwrap().clone();
                let project = repository
                    .create_project(&object(json!({ "name": "garden", "path": folder })))
                    .unwrap();
                crate::project_git_remote::ensure_published_project_git_remote_probed(
                    &project, true,
                );
                let project = project["projectId"].as_str().unwrap().to_string();
                let session = repository
                    .create_session(
                        &object(json!({
                            "projectId": project, "kind": "agent", "agentId": "codex",
                            "title": params["title"], "lifecycleState": "running",
                            "providerState": { "lifecycleState": "exists" },
                        })),
                        false,
                    )
                    .unwrap();
                let key = (project, session["sessionId"].as_str().unwrap().to_string());
                crate::coordinators::insert_coordinator(&db, &key.0, &key.1, "", "").unwrap();
                if params["picked"] == true {
                    crate::coordinators::set_main_coordinator(&db, &repository, &key, None)
                        .unwrap();
                }
                json!({"projectId": key.0, "sessionId": key.1})
            }
            // Which main coordinator this computer says leads, over the approved link.
            "joined_main" => {
                let (status, body) = post(
                    &state,
                    crate::coordinators::JOINED_MAIN_ENDPOINT,
                    &state.auth_token,
                    json!({}),
                )
                .await;
                assert_eq!(status, StatusCode::OK, "{body}");
                body["result"].clone()
            }
            _ => {
                let (status, response) = post_with_owner_header(
                    &state,
                    pairs::ENDPOINT,
                    &state.auth_token,
                    Some(&owner_door),
                    params,
                )
                .await;
                assert_eq!(
                    status,
                    StatusCode::OK,
                    "Owner could not manage the pair: {response}"
                );
                response["result"].clone()
            }
        };
        println!("PRIVATE {result}");
        std::io::stdout().flush().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_read_setting_version_and_coordinator_list_cross_relay_and_respect_access() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let (_remote_dir, remote) = temp_state("S5r");
    let (_local_dir, local) = temp_state("S6l");

    // Write distinct settings on each computer so we prove the relay answers for S5r, never S6l.
    let remote_settings = crate::shared_settings_file::shared_settings_path(&remote.paths);
    std::fs::create_dir_all(remote_settings.parent().unwrap()).unwrap();
    std::fs::write(
        &remote_settings,
        r#"{"coordinatorUseV2":true,"agentSignIns":{"claude":"secret"},"downloadProxyUrl":"http://user:pw@proxy:8080"}"#,
    )
    .unwrap();
    let local_settings = crate::shared_settings_file::shared_settings_path(&local.paths);
    std::fs::create_dir_all(local_settings.parent().unwrap()).unwrap();
    std::fs::write(&local_settings, r#"{"coordinatorUseV2":false}"#).unwrap();

    // Seed one coordinator on the remote computer only.
    {
        let db = open_gxserver_database(&remote.paths).unwrap();
        let repository = DomainRepository::new(&db, remote.metadata.server_id.as_str());
        let folder = _remote_dir.path().join("remote-proj");
        std::fs::create_dir_all(&folder).unwrap();
        let project = repository
            .create_project(
                json!({ "name": "RemoteProj", "path": folder })
                    .as_object()
                    .unwrap(),
            )
            .unwrap();
        let project_id = project["projectId"].as_str().unwrap().to_string();
        let session = repository
            .create_session(
                json!({
                    "projectId": project_id,
                    "kind": "agent",
                    "agentId": "codex",
                    "title": "Remote Coord",
                    "lifecycleState": "running",
                    "providerState": { "lifecycleState": "exists" },
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap();
        let session_id = session["sessionId"].as_str().unwrap();
        crate::coordinators::insert_coordinator(&db, &project_id, session_id, "Ship", "").unwrap();
    }

    let remote_url = serve(remote.clone()).await;
    let peer_token = grant(&remote, "S6l", true, false)
        .await
        .expect("peer token");
    register(
        &local,
        json!({
            "serverId": "S5r",
            "name": "RemoteBox",
            "baseUrl": remote_url,
            "token": peer_token,
            "agentAccess": true,
        }),
    )
    .await;

    // 1. Version (/api/health/server) crosses the relay and identifies S5r.
    let health = route_http(
        local.clone(),
        request(
            Method::GET,
            "/api/computers/S5r/relay/api/health/server",
            &local.auth_token,
            None,
        ),
        "health".into(),
    )
    .await;
    assert_eq!(health.response.status(), StatusCode::OK);
    let health_body = response_json(health.response).await;
    assert_eq!(health_body["serverId"], json!("S5r"));
    assert_eq!(health_body["version"], json!(remote.version));

    // 2. /api/readSetting returns S5r's value (true), never S6l's (false), and names S5r.
    let (status, body) = post(
        &local,
        "/api/computers/S5r/relay/api/readSetting",
        &local.auth_token,
        json!({ "key": "coordinatorUseV2" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["key"], json!("coordinatorUseV2"));
    assert_eq!(body["result"]["value"], json!(true));
    assert_eq!(body["result"]["source"], json!("file"));
    assert_eq!(body["result"]["computer"]["serverId"], json!("S5r"));

    // 3. Secrets, sign-ins, and sensitive keys are refused (403) across the relay.
    for blocked in [
        "agentSignIns",
        "downloadProxyUrl",
        "remoteMachines",
        "chatStatusLineCommand",
    ] {
        let (status, body) = post(
            &local,
            "/api/computers/S5r/relay/api/readSetting",
            &local.auth_token,
            json!({ "key": blocked }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{blocked}: {body}");
    }

    // 4. Unknown setting key is refused (400).
    let (status, body) = post(
        &local,
        "/api/computers/S5r/relay/api/readSetting",
        &local.auth_token,
        json!({ "key": "noSuchSettingKey" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    // 5. /api/listCoordinators crosses the relay and returns S5r's coordinator.
    let (status, body) = post(
        &local,
        "/api/computers/S5r/relay/api/listCoordinators",
        &local.auth_token,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let coords = body["result"]["coordinators"].as_array().unwrap();
    assert_eq!(coords.len(), 1);
    assert_eq!(coords[0]["title"], json!("Remote Coord"));

    // 6. Settings writes are still refused over the relay.
    let (status, body) = post(
        &local,
        "/api/computers/S5r/relay/api/dispatchRendererCommand",
        &local.auth_token,
        json!({ "action": "updateSettingsPatch", "payload": { "patch": { "coordinatorUseV2": false } } }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");

    // 7. Turning Agent access off on S5r blocks all three reads.
    register(
        &local,
        json!({
            "serverId": "S5r",
            "name": "RemoteBox",
            "baseUrl": remote_url,
            "token": peer_token,
            "agentAccess": false,
        }),
    )
    .await;
    let health_off = route_http(
        local.clone(),
        request(
            Method::GET,
            "/api/computers/S5r/relay/api/health/server",
            &local.auth_token,
            None,
        ),
        "health-off".into(),
    )
    .await;
    assert_eq!(health_off.response.status(), StatusCode::FORBIDDEN);
    for path in [
        "/api/computers/S5r/relay/api/readSetting",
        "/api/computers/S5r/relay/api/listCoordinators",
    ] {
        let (status, body) = post(
            &local,
            path,
            &local.auth_token,
            json!({ "key": "coordinatorUseV2" }),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }
}
