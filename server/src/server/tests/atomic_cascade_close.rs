//! Atomic cascade close: closing a coordinator, sub-coordinator, worker with subworkers, or a
//! batch of parent + child sessions commits all state changes in one `presentation_write`
//! transaction and broadcasts deltas bottom-up (children/leaves first, parent last) so nested rows
//! never flash into the top-level sidebar and never vanish one by one.

use super::*;
use crate::agents::lead_links::write_lead_link;
use crate::agents::subworker_links::add_subworker_link;
use crate::coordinators::{insert_coordinator, link_thread, read_thread, set_thread_resolved};

fn create_test_session(
    repository: &DomainRepository<'_>,
    project_id: &str,
    title: &str,
    lifecycle_state: &str,
    extra: Option<Value>,
) -> String {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    params.insert("kind".to_string(), json!("agent"));
    params.insert("surface".to_string(), json!("workspace"));
    params.insert("lifecycleState".to_string(), json!(lifecycle_state));
    params.insert("title".to_string(), json!(title));
    params.insert("agentId".to_string(), json!("claude"));
    if let Some(extra) = extra.and_then(|v| v.as_object().cloned()) {
        for (k, v) in extra {
            params.insert(k, v);
        }
    }
    let session = repository
        .create_session_transactional(&params, false)
        .expect("create session");
    session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

fn drain_presentation_deltas(
    rx: &mut tokio::sync::broadcast::Receiver<crate::events::EventPayload>,
) -> Vec<(i64, Value)> {
    let mut deltas = Vec::new();
    while let Ok(event) = rx.try_recv() {
        if event["type"].as_str() == Some("presentationDelta") {
            let rev = event["revision"].as_i64().unwrap_or_default();
            deltas.push((rev, event["delta"].clone()));
        }
    }
    deltas
}

#[tokio::test]
async fn closing_coordinator_emits_children_and_subworkers_before_parent_atomically() {
    let temp = tempfile::tempdir().expect("tempdir");
    crate::zmx::provider::close_test_zmx::install(temp.path());
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let project_dir = temp.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let project =
        add_project_path_for_server_test(state.clone(), &token, &project_dir, Some("Proj")).await;
    let project_id = project["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();

    let (coord_id, w1_id, w2_done_id, subcoord_id, grandchild_id, subworker_id) = {
        let db = open_gxserver_database(&paths).expect("db");
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let coord = create_test_session(&repo, &project_id, "Coordinator", "running", None);
        let w1 = create_test_session(&repo, &project_id, "Worker 1", "running", None);
        let w2 = create_test_session(&repo, &project_id, "Worker Done", "sleeping", None);
        let subcoord = create_test_session(&repo, &project_id, "Sub Coordinator", "running", None);
        let grandchild = create_test_session(&repo, &project_id, "Grandchild", "running", None);
        let subworker = create_test_session(&repo, &project_id, "Subworker", "running", None);

        insert_coordinator(&db, &project_id, &coord, "goal", "").expect("coord");
        link_thread(&db, &project_id, &w1, &project_id, &coord, "w1").expect("t1");
        link_thread(&db, &project_id, &w2, &project_id, &coord, "w2").expect("t2");
        set_thread_resolved(&db, &project_id, &w2, true).expect("resolve w2");
        insert_coordinator(&db, &project_id, &subcoord, "subgoal", "").expect("subcoord");
        link_thread(&db, &project_id, &subcoord, &project_id, &coord, "sub").expect("tsub");
        link_thread(&db, &project_id, &grandchild, &project_id, &subcoord, "gc").expect("tgc");
        add_subworker_link(
            &db,
            "",
            &(project_id.clone(), subworker.clone()),
            &(project_id.clone(), w1.clone()),
            "Subworker",
        )
        .expect("subworker link");
        (coord, w1, w2, subcoord, grandchild, subworker)
    };

    let mut rx = state.event_hub.subscribe();
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/transitionSession",
            &token,
            json!({
                "params": {
                    "action": "close",
                    "projectId": project_id,
                    "sessionId": coord_id,
                    "reason": "gpui-sidebar",
                    "closeSource": "desktop.sidebarRowButton",
                }
            }),
        ),
        "req-close-coord".to_string(),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);
    let body = response_json(response.response).await;
    assert_eq!(body["result"]["closedThreads"].as_u64(), Some(4));

    let deltas = drain_presentation_deltas(&mut rx);
    // Every delta must be a removal with strictly contiguous monotonic revisions, leaves BEFORE parents.
    let removed_order: Vec<String> = deltas
        .iter()
        .filter(|(_, d)| d["type"].as_str() == Some("sessionRemoved"))
        .map(|(_, d)| d["sessionId"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(removed_order.len(), 6, "all 6 sessions removed: {deltas:?}");
    let pos = |id: &str| {
        removed_order
            .iter()
            .position(|entry| entry == id)
            .unwrap_or_else(|| panic!("{id} missing from {removed_order:?}"))
    };
    assert!(
        pos(&subworker_id) < pos(&w1_id),
        "subworker must vanish before its worker: {removed_order:?}"
    );
    assert!(
        pos(&grandchild_id) < pos(&subcoord_id),
        "grandchild must vanish before its sub-coordinator: {removed_order:?}"
    );
    for child in [
        &w1_id,
        &w2_done_id,
        &subcoord_id,
        &grandchild_id,
        &subworker_id,
    ] {
        assert!(
            pos(child) < pos(&coord_id),
            "child {child} must vanish before root coordinator: {removed_order:?}"
        );
    }
    // Revisions must be contiguous (all reserved inside one presentation_write transaction).
    for pair in deltas.windows(2) {
        assert_eq!(pair[1].0, pair[0].0 + 1);
    }

    // Verify durable DB state: all 6 stopped and threads marked closedWithCoordinatorAt.
    let db = open_gxserver_database(&paths).expect("db");
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    for id in [
        &coord_id,
        &w1_id,
        &w2_done_id,
        &subcoord_id,
        &grandchild_id,
        &subworker_id,
    ] {
        let session = repo
            .get_session(&project_id, id)
            .expect("get")
            .expect("exists");
        assert_eq!(session["lifecycleState"].as_str(), Some("stopped"), "{id}");
    }
    assert!(read_thread(&db, &project_id, &w1_id)
        .expect("thread")
        .expect("exists")
        .closed_with_coordinator_at
        .is_some());
}

#[tokio::test]
async fn closing_worker_under_open_coordinator_reparents_subworker_before_worker_removal() {
    let temp = tempfile::tempdir().expect("tempdir");
    crate::zmx::provider::close_test_zmx::install(temp.path());
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let project_dir = temp.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let project =
        add_project_path_for_server_test(state.clone(), &token, &project_dir, Some("Proj")).await;
    let project_id = project["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();

    let (coord_id, w1_id, sw_id) = {
        let db = open_gxserver_database(&paths).expect("db");
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let coord = create_test_session(&repo, &project_id, "Coordinator", "running", None);
        let w1 = create_test_session(&repo, &project_id, "Worker", "running", None);
        let sw = create_test_session(&repo, &project_id, "Subworker", "running", None);
        insert_coordinator(&db, &project_id, &coord, "goal", "").expect("coord");
        link_thread(&db, &project_id, &w1, &project_id, &coord, "w1").expect("t1");
        add_subworker_link(
            &db,
            "",
            &(project_id.clone(), sw.clone()),
            &(project_id.clone(), w1.clone()),
            "Subworker",
        )
        .expect("subworker link");
        (coord, w1, sw)
    };

    let mut rx = state.event_hub.subscribe();
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/transitionSession",
            &token,
            json!({
                "params": {
                    "action": "close",
                    "projectId": project_id,
                    "sessionId": w1_id,
                }
            }),
        ),
        "req-close-worker".to_string(),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);

    let deltas = drain_presentation_deltas(&mut rx);
    let sw_update_idx = deltas
        .iter()
        .position(|(_, d)| {
            d["type"].as_str() == Some("sessionPresentationChanged")
                && d["session"]["sessionId"].as_str() == Some(sw_id.as_str())
                && d["session"]["leadSessionId"].as_str() == Some(coord_id.as_str())
        })
        .expect("subworker must be reparented to coordinator");
    let worker_remove_idx = deltas
        .iter()
        .position(|(_, d)| {
            d["type"].as_str() == Some("sessionRemoved")
                && d["sessionId"].as_str() == Some(w1_id.as_str())
        })
        .expect("worker removed");
    assert!(
        sw_update_idx < worker_remove_idx,
        "subworker must reparent before worker removal so it never pops out: {deltas:?}"
    );
}

#[tokio::test]
async fn batch_close_sessions_closes_lead_workers_before_lead_in_one_atomic_write() {
    let temp = tempfile::tempdir().expect("tempdir");
    crate::zmx::provider::close_test_zmx::install(temp.path());
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let project_dir = temp.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let project =
        add_project_path_for_server_test(state.clone(), &token, &project_dir, Some("Proj")).await;
    let project_id = project["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();

    let (lead_id, w1_id, w2_id) = {
        let db = open_gxserver_database(&paths).expect("db");
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let lead = create_test_session(&repo, &project_id, "Lead", "running", None);
        let w1 = create_test_session(&repo, &project_id, "Linked 1", "running", None);
        let w2 = create_test_session(&repo, &project_id, "Linked 2", "running", None);
        write_lead_link(
            &db,
            &(project_id.clone(), w1.clone()),
            &(project_id.clone(), lead.clone()),
            false,
        )
        .expect("link 1");
        write_lead_link(
            &db,
            &(project_id.clone(), w2.clone()),
            &(project_id.clone(), lead.clone()),
            false,
        )
        .expect("link 2");
        (lead, w1, w2)
    };

    let mut rx = state.event_hub.subscribe();
    // Pass lead FIRST in the request to prove gxserver reorders children-first!
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/closeSessions",
            &token,
            json!({
                "params": {
                    "sessions": [
                        { "projectId": project_id, "sessionId": lead_id },
                        { "projectId": project_id, "sessionId": w1_id },
                        { "projectId": project_id, "sessionId": w2_id },
                    ],
                    "closeSource": "desktop.closeGroup",
                }
            }),
        ),
        "req-batch-close".to_string(),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);
    let body = response_json(response.response).await;
    assert_eq!(body["result"]["closedCount"].as_u64(), Some(3));

    let deltas = drain_presentation_deltas(&mut rx);
    let removed_order: Vec<String> = deltas
        .iter()
        .filter(|(_, d)| d["type"].as_str() == Some("sessionRemoved"))
        .map(|(_, d)| d["sessionId"].as_str().unwrap_or_default().to_string())
        .collect();
    assert_eq!(removed_order.len(), 3);
    assert_eq!(
        removed_order.last().map(String::as_str),
        Some(lead_id.as_str()),
        "linked workers must vanish before their lead: {removed_order:?}"
    );
}

#[tokio::test]
async fn closing_coordinator_reports_awake_claude_cloud_thread_in_kept_open_sessions() {
    let temp = tempfile::tempdir().expect("tempdir");
    crate::zmx::provider::close_test_zmx::install(temp.path());
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let project_dir = temp.path().join("proj");
    std::fs::create_dir_all(&project_dir).expect("project dir");
    let project =
        add_project_path_for_server_test(state.clone(), &token, &project_dir, Some("Proj")).await;
    let project_id = project["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();

    let (coord_id, normal_id, cloud_id, cloud_subworker_id) = {
        let db = open_gxserver_database(&paths).expect("db");
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let coord = create_test_session(&repo, &project_id, "Coordinator", "running", None);
        let normal = create_test_session(&repo, &project_id, "Normal Worker", "running", None);
        let cloud = create_test_session(
            &repo,
            &project_id,
            "Cloud Worker",
            "running",
            Some(json!({
                "runtimeSettings": {
                    "claudeCloud": {
                        "state": "running",
                        "url": "https://claude.ai/code/session_abc123",
                    }
                }
            })),
        );
        let cloud_subworker =
            create_test_session(&repo, &project_id, "Cloud Subworker", "running", None);
        insert_coordinator(&db, &project_id, &coord, "goal", "").expect("coord");
        link_thread(&db, &project_id, &normal, &project_id, &coord, "n").expect("tn");
        link_thread(&db, &project_id, &cloud, &project_id, &coord, "c").expect("tc");
        add_subworker_link(
            &db,
            "",
            &(project_id.clone(), cloud_subworker.clone()),
            &(project_id.clone(), cloud.clone()),
            "Cloud Subworker",
        )
        .expect("cloud subworker");
        (coord, normal, cloud, cloud_subworker)
    };

    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/transitionSession",
            &token,
            json!({
                "params": {
                    "action": "close",
                    "projectId": project_id,
                    "sessionId": coord_id,
                }
            }),
        ),
        "req-close-coord-cloud".to_string(),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);
    let body = response_json(response.response).await;
    let kept = body["result"]["keptOpenSessions"]
        .as_array()
        .expect("keptOpenSessions");
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0]["sessionId"].as_str(), Some(cloud_id.as_str()));

    let db = open_gxserver_database(&paths).expect("db");
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    assert_eq!(
        repo.get_session(&project_id, &normal_id).unwrap().unwrap()["lifecycleState"].as_str(),
        Some("stopped")
    );
    assert_eq!(
        repo.get_session(&project_id, &cloud_id).unwrap().unwrap()["lifecycleState"].as_str(),
        Some("sleeping")
    );
    // An awake Claude cloud thread kept asleep must NOT be marked closedWithCoordinatorAt,
    // and its subworker must NOT be cascade-closed while the cloud thread stays open.
    assert!(read_thread(&db, &project_id, &normal_id)
        .expect("normal thread")
        .expect("exists")
        .closed_with_coordinator_at
        .is_some());
    assert!(read_thread(&db, &project_id, &cloud_id)
        .expect("cloud thread")
        .expect("exists")
        .closed_with_coordinator_at
        .is_none());
    assert_eq!(
        repo.get_session(&project_id, &cloud_subworker_id)
            .unwrap()
            .unwrap()["lifecycleState"]
            .as_str(),
        Some("running")
    );
}

/// Closing the main coordinator, alone or in a batch, closes its own worker; the one it only
/// stands in for stays open and is sent to where it goes next, after the removals.
#[tokio::test]
async fn closing_the_main_coordinator_leaves_the_worker_it_stands_in_for() {
    for batch in [false, true] {
        let temp = tempfile::tempdir().expect("tempdir");
        crate::zmx::provider::close_test_zmx::install(temp.path());
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        let state = test_app_state(paths.clone());
        let token = state.auth_token.clone();
        let project_dir = temp.path().join("proj");
        std::fs::create_dir_all(&project_dir).expect("project dir");
        let project =
            add_project_path_for_server_test(state.clone(), &token, &project_dir, Some("Proj"))
                .await;
        let project_id = project["projectId"].as_str().expect("id").to_string();

        let db = open_gxserver_database(&paths).expect("db");
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let new = |title: &str, lifecycle: &str| {
            create_test_session(&repo, &project_id, title, lifecycle, None)
        };
        let (main, own) = (new("Main", "running"), new("Own", "running"));
        let (closed, left) = (new("Closed", "stopped"), new("Left", "running"));
        let next = new("Next", "running");
        for coordinator in [&main, &closed, &next] {
            insert_coordinator(&db, &project_id, coordinator, "goal", "").expect("coordinator");
        }
        let main_key = (project_id.clone(), main.clone());
        crate::coordinators::set_main_coordinator(&db, &repo, &main_key, None).expect("main");
        link_thread(&db, &project_id, &own, &project_id, &main, "own").expect("own");
        link_thread(&db, &project_id, &left, &project_id, &closed, "left").expect("left");
        crate::server::left_workers_refresh::remember_places(&state, &repo);

        let mut rx = state.event_hub.subscribe();
        let (path, params) = if batch {
            let sessions = json!([{ "projectId": project_id, "sessionId": main }]);
            ("/api/closeSessions", json!({ "sessions": sessions }))
        } else {
            let close = json!({ "action": "close", "projectId": project_id, "sessionId": main });
            ("/api/transitionSession", close)
        };
        let response = route_http(
            state.clone(),
            rpc_request(path, &token, json!({ "params": params })),
            "req-close-main".to_string(),
        )
        .await;
        assert_eq!(response.response.status(), StatusCode::OK);

        let lifecycle = |id: &str| {
            repo.get_session(&project_id, id).unwrap().unwrap()["lifecycleState"].clone()
        };
        assert_eq!(lifecycle(&main), json!("stopped"));
        assert_eq!(lifecycle(&own), json!("stopped"));
        assert_eq!(lifecycle(&left), json!("running"));

        let deltas = drain_presentation_deltas(&mut rx);
        let removed: Vec<usize> = (0..deltas.len())
            .filter(|&at| deltas[at].1["type"] == json!("sessionRemoved"))
            .collect();
        assert_eq!(removed.len(), 2, "only the two that closed: {deltas:?}");
        let sent: Vec<usize> = (0..deltas.len())
            .filter(|&at| deltas[at].1.pointer("/session/sessionId") == Some(&json!(left)))
            .collect();
        assert!(!sent.is_empty(), "the worker is sent again: {deltas:?}");
        assert!(sent.iter().all(|at| *at > removed[1]), "{deltas:?}");
        let row = &deltas[*sent.last().expect("sent")].1["session"];
        assert_eq!(row["coordinatorSessionId"], json!(next));
        assert_eq!(row["coordinatorStandsIn"], json!(true));
    }
}
