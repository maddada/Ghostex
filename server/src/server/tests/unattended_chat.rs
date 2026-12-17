//! A finished turn in a chat that is open on screen goes into Notifications already read only
//! while somebody is at the computer (GitHub #1816).

use super::*;

/// The `readAt` of the row a turn leaves that ends while the app says the chat is on
/// screen in a focused window.
async fn row_of_a_turn_ending_on_screen(user_present: bool) -> Value {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let project = repository
        .create_project(
            json!({ "name": "Unattended", "path": temp.path() })
                .as_object()
                .expect("project params"),
        )
        .expect("project");
    let session = repository
        .create_session(
            json!({
                "projectId": project["projectId"], "kind": "agent", "agentId": "codex",
                "title": "Finish a turn", "lifecycleState": "running",
                "providerState": { "lifecycleState": "exists" },
                "runtimeSettings": { "agentName": "codex", "agentActivity": { "activity": "working" } },
            })
            .as_object()
            .expect("session params"),
            false,
        )
        .expect("session");
    let call = |endpoint: &'static str, params: Value| {
        route_http(
            state.clone(),
            rpc_request(endpoint, &state.auth_token, json!({ "params": params })),
            format!("request-{endpoint}"),
        )
    };
    let reported = call(
        "/api/reportClientActivity",
        json!({
            "source": "desktop", "holderId": "desktop-1", "interaction": false,
            "windowFocused": true, "userPresent": user_present,
            "viewedSessions": [{
                "projectId": session["projectId"], "sessionId": session["sessionId"],
            }],
        }),
    )
    .await;
    assert_eq!(reported.response.status(), StatusCode::OK);
    let stopped = call(
        "/api/ingestAgentHookEvent",
        json!({
            "projectId": session["projectId"], "sessionId": session["sessionId"],
            "agentName": "codex", "eventName": "Stop", "rawEventName": "Stop", "status": "idle",
        }),
    )
    .await;
    assert_eq!(stopped.response.status(), StatusCode::OK);
    db.query_row(
        "SELECT readAt FROM notification_feed WHERE sessionId = ?1",
        [session["sessionId"].as_str().expect("sessionId")],
        |row| Ok(json!(row.get::<_, Option<String>>(0)?)),
    )
    .expect("the turn's row")
}

#[tokio::test]
async fn a_turn_ending_on_an_unattended_screen_stays_unread() {
    let read_at = row_of_a_turn_ending_on_screen(false).await;
    assert_eq!(read_at, Value::Null);
}

#[tokio::test]
async fn a_turn_ending_in_front_of_the_user_is_already_read() {
    let read_at = row_of_a_turn_ending_on_screen(true).await;
    assert!(read_at.is_string());
}
