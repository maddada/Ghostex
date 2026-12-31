//! What an agent may change in Ghostex for the user (agent_controls/): what asks first, the one
//! list of it all, and Undo.

use super::*;
use crate::notification_feed::store::{
    insert_row_superseding_nothing, NewNotificationFeedRow, NOTIFICATION_FEED_KIND_FINISHED,
    NOTIFICATION_FEED_KIND_NEEDS_INPUT, NOTIFICATION_FEED_KIND_SECURITY,
};
use crate::security::{Principal, SessionRole};

struct Controls {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
    session: String,
    agent: String,
}

impl Controls {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).expect("db");
        let repository = crate::domain::DomainRepository::new(&db, "S7k");
        let project = repository
            .create_project(
                json!({ "name": "App", "path": temp.path() })
                    .as_object()
                    .expect("params"),
            )
            .expect("project")["projectId"]
            .as_str()
            .expect("id")
            .to_string();
        let session = repository
            .create_session(
                json!({"agentId": "claude", "kind": "agent", "projectId": project, "title": "Tidy up"})
                    .as_object()
                    .expect("params"),
                true,
            )
            .expect("session")["sessionId"]
            .as_str()
            .expect("id")
            .to_string();
        drop(db);
        let agent =
            state
                .security
                .session_tokens
                .mint_session(&project, &session, SessionRole::Agent);
        Self {
            _temp: temp,
            state,
            project,
            session,
            agent,
        }
    }

    async fn answer(&self, token: &str, params: Value) -> (StatusCode, Value) {
        let request = rpc_request(
            "/api/agentControls",
            token,
            json!({ "protocolVersion": 1, "params": params }),
        );
        let response = handle_http_request(self.state.clone(), request)
            .await
            .expect("response");
        let status = response.status();
        (status, response_json(response).await)
    }

    async fn ok(&self, token: &str, params: Value) -> Value {
        let (status, body) = self.answer(token, params.clone()).await;
        assert_eq!(status, StatusCode::OK, "{params}: {body}");
        body["result"].clone()
    }

    /// The call is one the user has to approve, and nothing changed yet.
    async fn asks(&self, params: Value) -> String {
        let (status, body) = self.answer(&self.agent, params.clone()).await;
        assert_ne!(status, StatusCode::OK, "{params}: {body}");
        assert_eq!(body["error"], "approvalRequired", "{params}: {body}");
        body["approval"]["id"]
            .as_str()
            .expect("approval id")
            .to_string()
    }

    /// The user approves, and the agent's command repeats itself as the CLI does.
    async fn approved(&self, mut params: Value) -> Value {
        let id = self.asks(params.clone()).await;
        self.state
            .security
            .approvals
            .approve_plain(&id, &Principal::LocalAgent, crate::security::now_ms())
            .expect("approve");
        params[ghostex_gx_protocol::approval::APPROVAL_ID_PARAM] = json!(id);
        self.ok(&self.agent, params).await
    }

    async fn changes(&self) -> Vec<Value> {
        self.ok(&self.agent, json!({"op": "changes"})).await["changes"]
            .as_array()
            .expect("changes")
            .clone()
    }

    async fn feature_on(&self, name: &str) -> bool {
        let list = self.ok(&self.agent, json!({"op": "features"})).await;
        let row = list["features"]
            .as_array()
            .expect("features")
            .iter()
            .find(|row| row["title"] == name)
            .unwrap_or_else(|| panic!("no feature {name}"))
            .clone();
        row["on"] == true
    }
}

fn feature(name: &str, on: bool) -> Value {
    json!({"op": "change", "control": "feature", "name": name, "on": on})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_feature_goes_off_at_once_and_on_only_with_the_users_approve() {
    let controls = Controls::new();
    let (agent, user) = (controls.agent.clone(), controls.state.auth_token.clone());
    let name = "Session notes";
    controls.ok(&user, feature(name, true)).await;
    assert!(controls.feature_on(name).await);
    assert!(
        controls.changes().await.is_empty(),
        "the user's own change is not on the list"
    );

    let answer = controls.ok(&agent, feature(name, false)).await;
    assert_eq!(answer["changed"], true);
    assert!(!controls.feature_on(name).await);
    controls.asks(feature(name, true)).await;

    let changes = controls.changes().await;
    assert_eq!(changes.len(), 1, "one change, listed once: {changes:?}");
    assert_eq!(
        (&changes[0]["who"], &changes[0]["canUndo"]),
        (&json!("Tidy up"), &json!(true))
    );
    // Undoing it turns the feature on, so it asks an agent for the same card.
    let undo = json!({"op": "undo", "id": changes[0]["id"]});
    controls.asks(undo.clone()).await;
    assert!(!controls.feature_on(name).await);

    controls.ok(&user, undo.clone()).await;
    assert!(controls.feature_on(name).await);
    let changes = controls.changes().await;
    assert_eq!(
        (&changes[0]["undoneBy"], &changes[0]["canUndo"]),
        (&json!("you"), &json!(false))
    );
    let (status, _) = controls.answer(&user, undo).await;
    assert_ne!(status, StatusCode::OK, "it is undone only once");

    controls.ok(&agent, feature(name, false)).await;
    controls.approved(feature(name, true)).await;
    assert!(controls.feature_on(name).await);
    assert_eq!(controls.changes().await[0]["who"], "Tidy up");
}

#[tokio::test(flavor = "multi_thread")]
async fn which_model_threads_use_asks_first() {
    let controls = Controls::new();
    controls
        .asks(json!({"op": "change", "control": "lowUsage", "choice": "ask"}))
        .await;
    assert!(controls.changes().await.is_empty());
    controls
        .approved(json!({"op": "change", "control": "lowUsage", "choice": "ask"}))
        .await;
    assert_eq!(controls.changes().await.len(), 1);
    // The older routes to the same setup are no way around the card.
    for (path, params) in [
        ("setCoordinatorSettings", json!({"lowUsage": "ask"})),
        ("setCoordinatorSetup", json!({"default": null})),
        ("copyCoordinatorSettings", json!({"op": "undo"})),
        (
            "coordinatorWorkMenu",
            json!({"op": "pick", "kind": "large", "key": "claude:opus"}),
        ),
    ] {
        let request = rpc_request(
            &format!("/api/{path}"),
            &controls.agent,
            json!({ "protocolVersion": 1, "params": params }),
        );
        let response = handle_http_request(controls.state.clone(), request)
            .await
            .expect("response");
        let body = response_json(response).await;
        assert_eq!(body["error"], "approvalRequired", "{path}: {body}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_closed_project_is_listed_and_comes_back() {
    let controls = Controls::new();
    let agent = controls.agent.clone();
    let close = json!({"op": "change", "control": "projectOpen", "projectId": controls.project, "on": false});
    assert_eq!(controls.ok(&agent, close.clone()).await["changed"], true);
    assert_eq!(controls.ok(&agent, close).await["changed"], false);
    let changes = controls.changes().await;
    assert_eq!(changes.len(), 1);
    let undone = controls
        .ok(&agent, json!({"op": "undo", "id": changes[0]["id"]}))
        .await;
    assert_eq!(undone["undone"]["undoneBy"], "Tidy up");
    let reopen = json!({"op": "change", "control": "projectOpen", "projectId": controls.project, "on": true});
    assert_eq!(controls.ok(&agent, reopen).await["changed"], false);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_undo_never_loses_a_newer_choice() {
    let controls = Controls::new();
    let (agent, user) = (controls.agent.clone(), controls.state.auth_token.clone());
    let name = |name: &str| json!({"op": "change", "control": "computerName", "name": name});
    controls.ok(&agent, name("Studio")).await;
    controls.ok(&user, name("Office")).await;
    let changes = controls.changes().await;
    assert_eq!(changes[0]["canUndo"], false);
    let (status, _) = controls
        .answer(&agent, json!({"op": "undo", "id": changes[0]["id"]}))
        .await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_change_is_not_undone_past_a_newer_one() {
    let controls = Controls::new();
    let agent = controls.agent.clone();
    let name = |name: &str| json!({"op": "change", "control": "computerName", "name": name});
    for next in ["Studio", "Office", "Studio"] {
        controls.ok(&agent, name(next)).await;
    }
    let changes = controls.changes().await;
    let count = json!({"op": "changes", "countOnly": true});
    let count = controls.ok(&agent, count).await;
    assert_eq!(count, json!({"count": changes.len()}));
    let undo = |index: usize| json!({"op": "undo", "id": changes[index]["id"]});
    let (status, _) = controls.answer(&agent, undo(2)).await;
    assert_ne!(
        status,
        StatusCode::OK,
        "the first Studio is not the last word"
    );
    controls.ok(&agent, undo(0)).await;
    controls.ok(&agent, undo(1)).await;
    controls.ok(&agent, undo(2)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn two_agents_defaults_saved_together_both_stay() {
    let controls = Controls::new();
    let agent = controls.agent.clone();
    let default = |agent: &str, effort: &str| json!({"op": "change", "control": "agentDefault", "agent": agent, "effort": effort});
    tokio::join!(
        controls.ok(&agent, default("claude", "low")),
        controls.ok(&agent, default("codex", "low"))
    );
    let saved = crate::shared_settings_file::read_shared_settings(&controls.state.paths)
        .expect("saved settings");
    let efforts = saved["agentDefaultEfforts"].as_object().expect("efforts");
    assert_eq!(efforts.len(), 2, "{efforts:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn clearing_a_feature_switch_that_defaults_to_on_asks() {
    let controls = Controls::new();
    let (agent, user) = (controls.agent.clone(), controls.state.auth_token.clone());
    controls.ok(&user, feature("Voice agent", false)).await;
    let request = rpc_request(
        "/api/dispatchRendererCommand",
        &agent,
        json!({ "protocolVersion": 1, "params": {
            "action": "updateSettingsPatch",
            "payload": { "patch": { "voiceAgentHidden": null } },
        } }),
    );
    let response = handle_http_request(controls.state.clone(), request)
        .await
        .expect("response");
    let body = response_json(response).await;
    assert_eq!(body["error"], "approvalRequired", "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn clearing_what_finished_keeps_questions_and_warnings() {
    let controls = Controls::new();
    let db = crate::storage::open_gxserver_database(&controls.state.paths).expect("db");
    let row = |kind, event: &str| {
        insert_row_superseding_nothing(
            &db,
            NewNotificationFeedRow {
                project_id: controls.project.clone(),
                session_id: controls.session.clone(),
                kind,
                title: event.to_string(),
                subtitle: String::new(),
                body: String::new(),
                agent_name: None,
                attention_event_id: Some(event.to_string()),
            },
        )
        .expect("row");
    };
    row(NOTIFICATION_FEED_KIND_FINISHED, "done");
    row(NOTIFICATION_FEED_KIND_FINISHED, "worker-ask:1");
    row(NOTIFICATION_FEED_KIND_NEEDS_INPUT, "question");
    row(NOTIFICATION_FEED_KIND_SECURITY, "security");
    let later = chrono::Utc::now().timestamp_millis() + 60_000;
    let cleared = controls
        .ok(
            &controls.agent,
            json!({"op": "clearFinished", "beforeMs": later}),
        )
        .await;
    assert_eq!(cleared["notifications"], 1);
    let mut left: Vec<String> = db
        .prepare("SELECT attentionEventId FROM notification_feed")
        .expect("query")
        .query_map([], |row| row.get(0))
        .expect("rows")
        .collect::<rusqlite::Result<_>>()
        .expect("rows");
    left.sort();
    assert_eq!(left, ["question", "security", "worker-ask:1"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_with_the_token_file_is_asked_once_and_its_change_lands() {
    let controls = Controls::new();
    let own_session = format!("S7k:{}:{}", controls.project, controls.session);
    let call = |params: Value| {
        let mut request = rpc_request(
            "/api/agentControls",
            &controls.state.auth_token,
            json!({ "protocolVersion": 1, "params": params }),
        );
        request.headers_mut().insert(
            crate::audit::CALLER_SESSION_HEADER,
            own_session.parse().expect("header"),
        );
        let state = controls.state.clone();
        async move {
            let response = handle_http_request(state, request).await.expect("response");
            response_json(response).await
        }
    };
    let mut params = json!({"op": "change", "control": "lowUsage", "choice": "ask"});
    let asked = call(params.clone()).await;
    assert_eq!(asked["error"], "approvalRequired", "{asked}");
    let id = asked["approval"]["id"].as_str().expect("approval id");
    let user = Principal::Owner {
        device_id: "desk".to_string(),
    };
    controls
        .state
        .security
        .approvals
        .approve_plain(id, &user, crate::security::now_ms())
        .expect("approve");
    params[ghostex_gx_protocol::approval::APPROVAL_ID_PARAM] = json!(id);
    let done = call(params).await;
    assert_eq!(done["result"]["changed"], true, "{done}");
}
