//! When a coordinator's ended turn may say Finished (W1663, asked for several times): never while
//! its work goes on, whatever questions are open, and a question alerts once by itself. The rule is
//! server/src/coordinators/still_open.rs.

use super::*;

struct Shop {
    state: Arc<AppState>,
    _home: tempfile::TempDir,
    project: String,
    coordinator: String,
    worker: String,
}

/// Rows of the coordinator in the Notifications list: how many of `kind` alert (unread), and all.
fn rows(shop: &Shop, kind: &str) -> (i64, i64) {
    let db = open_gxserver_database(&shop.state.paths).expect("db");
    db.query_row(
        "SELECT COUNT(CASE WHEN readAt IS NULL THEN 1 END), COUNT(*) FROM notification_feed WHERE sessionId = ?1 AND kind = ?2",
        rusqlite::params![shop.coordinator, kind],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .expect("rows")
}

impl Shop {
    /// A coordinator with one worker that has reported and rests.
    fn new() -> Self {
        let home = tempfile::tempdir().expect("tempdir");
        let state = test_app_state(get_gxserver_paths(Some(home.path().to_path_buf())));
        let db = open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({ "name": "Shop", "path": home.path() })
                    .as_object()
                    .expect("project"),
            )
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let session = |title: &str| {
            repository
                .create_session(
                    json!({
                        "projectId": project, "kind": "agent", "agentId": "claude", "title": title,
                        "lifecycleState": "running", "runtimeSettings": { "agentName": "claude" },
                    })
                    .as_object()
                    .expect("session"),
                    false,
                )
                .expect("create session")["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string()
        };
        let (coordinator, worker) = (session("Shop Coordinator"), session("Billing Worker"));
        crate::coordinators::insert_coordinator(&db, &project, &coordinator, "Rollout", "")
            .expect("coordinator");
        crate::coordinators::mark_coordinator_v2(&db, &(project.clone(), coordinator.clone()))
            .expect("v2");
        db.execute(
            "INSERT INTO coordinator_threads(projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, reportedAt, createdAt, updatedAt) \
             VALUES (?1, ?2, ?1, ?3, 'Billing checks', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
            rusqlite::params![project, worker, coordinator],
        )
        .expect("thread");
        crate::coordinators::note_work_items_written();
        Self {
            state,
            _home: home,
            project,
            coordinator,
            worker,
        }
    }

    fn sql(&self, sql: &str, params: impl rusqlite::Params) {
        open_gxserver_database(&self.state.paths)
            .expect("db")
            .execute(sql, params)
            .expect("write");
        crate::coordinators::note_work_items_written();
    }

    fn activity(&self, session: &str, activity: &str) -> Value {
        let mut params = json!({
            "projectId": self.project, "sessionId": session, "agentName": "claude",
            "activity": activity,
        });
        if activity == "attention" {
            params["attentionSource"] = json!("turnComplete");
        }
        let params = params.as_object().cloned().expect("params");
        let endpoint = "/api/updateAgentActivity";
        let db = open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let result = crate::agents::dispatch_agent_endpoint(
            &repository,
            &db,
            &self.state.paths.home_dir,
            endpoint,
            &params,
            None,
        )
        .expect("activity")
        .result;
        crate::notification_feed::observe_agent_activity_result(
            &self.state,
            endpoint,
            &params,
            &result,
        );
        result
    }

    /// One turn of the coordinator; whether its end says Finished.
    fn turn_says_finished(&self) -> bool {
        self.activity(&self.coordinator, "working");
        let result = self.activity(&self.coordinator, "attention");
        let entered = result["enteredAttention"] == true;
        assert_eq!(entered, result["quietTurnEnd"] != true);
        assert_eq!(
            result["activity"]["activity"],
            if entered { "attention" } else { "idle" }
        );
        entered
    }

    fn setting(&self, session: &str, key: &str, value: Value) {
        self.sql(
            "UPDATE sessions SET runtimeSettingsJson = json_set(COALESCE(runtimeSettingsJson, '{}'), ?2, json(?3)) WHERE sessionId = ?1",
            rusqlite::params![session, format!("$.{key}"), value.to_string()],
        );
    }

    fn asks_a_question(&self) {
        self.setting(
            &self.coordinator,
            "sessionChatOpenQuestions",
            json!({ "ids": ["page"], "count": 1, "latestIds": ["page"], "latestCount": 1 }),
        );
    }

    fn item(&self, status: &str, waits: Value) {
        self.sql(
            "INSERT INTO coordinator_work_items(coordinatorProjectId, coordinatorSessionId, itemNumber, title, status, waitsJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 1, 'Billing', ?3, ?4, '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
            rusqlite::params![self.project, self.coordinator, status, waits.to_string()],
        );
    }

    /// The coordinator's chat: a message, and what it answered.
    fn chat(&self, asked: &str, answered: &str) {
        let path = self.state.paths.home_dir.join("coordinator.jsonl");
        std::fs::create_dir_all(&self.state.paths.home_dir).expect("home");
        let text = [
            json!({ "type": "user", "uuid": "u1", "timestamp": "2026-12-30T12:00:00.000Z",
                "message": { "role": "user", "content": asked } }),
            json!({ "type": "assistant", "uuid": "a1", "parentUuid": "u1",
                "timestamp": "2026-12-30T12:00:05.000Z",
                "message": { "id": "m1", "role": "assistant", "stop_reason": "end_turn",
                    "content": [{ "type": "text", "text": answered }] } }),
        ]
        .map(|row| format!("{row}\n"))
        .concat();
        std::fs::write(&path, text).expect("transcript");
        self.setting(&self.coordinator, "agentSessionPath", json!(path));
    }
}

/// The user's case: an open question switched the quiet rule off, and every turn after it rang.
#[tokio::test(flavor = "multi_thread")]
async fn ten_turns_with_a_working_thread_and_an_open_question_stay_quiet() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    for turn in 0..10 {
        if turn % 2 == 1 {
            shop.asks_a_question();
        }
        assert!(!shop.turn_says_finished(), "turn {turn}");
    }
    assert_eq!(rows(&shop, "finished"), (0, 0));
    assert_eq!(rows(&shop, "needsInput"), (0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn finished_is_said_once_nothing_is_open() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn_says_finished());
    // Its worker's own turn ends without a word, and the coordinator's next one may speak.
    shop.activity(&shop.worker, "attention");
    assert!(shop.turn_says_finished());
    assert_eq!(rows(&shop, "finished"), (1, 1));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_coordinator_without_threads_or_items_finishes() {
    let shop = Shop::new();
    shop.sql("DELETE FROM coordinator_threads", []);
    assert!(shop.turn_says_finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_no_coordinator_finishes_with_a_question_open() {
    let shop = Shop::new();
    shop.sql("DELETE FROM coordinator_threads", []);
    shop.sql("DELETE FROM coordinators", []);
    shop.asks_a_question();
    assert!(shop.turn_says_finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_item_that_waits_on_a_date_keeps_it_quiet() {
    let date =
        json!([{ "on": "date", "until": "2099-01-01", "since": "2026-12-30T12:00:00.000Z" }]);
    let shop = Shop::new();
    shop.item("waiting", date.clone());
    assert!(!shop.turn_says_finished());
    // Finished, set aside or picked up by nobody, it holds nothing.
    for status in ["later", "moving"] {
        let shop = Shop::new();
        shop.item(status, date.clone());
        assert!(shop.turn_says_finished(), "{status}");
    }
    shop.sql(
        "UPDATE coordinator_work_items SET finishedAt = '2026-12-30T13:00:00.000Z', status = 'finished'",
        [],
    );
    assert!(shop.turn_says_finished());
}

/// Right after a start the hooks read idle and the supervisor has not looked at the threads yet.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_does_not_make_a_working_thread_look_done() {
    let shop = Shop::new();
    shop.sql("UPDATE coordinator_threads SET observedWorking = 1", []);
    assert!(!shop.turn_says_finished());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_another_computer_counts() {
    let shop = Shop::new();
    shop.sql(
        "INSERT INTO coordinator_remote_threads(serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt) \
         VALUES ('S9zzz', 'P9', 'G9', ?1, ?2, 'Mac tests', 'Mac tests', 'working', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
        rusqlite::params![shop.project, shop.coordinator],
    );
    assert!(!shop.turn_says_finished());
    shop.sql(
        "UPDATE coordinator_remote_threads SET lastState = 'finished'",
        [],
    );
    assert!(shop.turn_says_finished());
}

/// With only a question left, a report's turn is no news, and an answer to the user is.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_question_left_finishes_only_for_the_users_message() {
    let shop = Shop::new();
    shop.asks_a_question();
    shop.chat(
        "<ghostex-system>\nA thread finished.\n</ghostex-system>",
        "The billing checks are done.",
    );
    assert!(!shop.turn_says_finished());
    shop.chat("How is it going?", "Everything is done but your question.");
    assert!(shop.turn_says_finished());
}

/// While work goes on, the answer to the user is listed, already read: nothing rings for it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_the_user_is_listed_without_an_alert() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    shop.chat("How is it going?", "Two of three checks are done.");
    assert!(!shop.turn_says_finished());
    assert_eq!(rows(&shop, "custom"), (0, 1));
    shop.chat(
        "<ghostex-system>\nA thread finished.\n</ghostex-system>",
        "Two of three checks are done.",
    );
    assert!(!shop.turn_says_finished());
    assert_eq!(rows(&shop, "custom"), (0, 1));
    assert_eq!(rows(&shop, "finished"), (0, 0));
}

/// The coordinator's own ask alerts when it is asked, once, and not again when its turn ends.
#[tokio::test(flavor = "multi_thread")]
async fn a_coordinators_own_ask_alerts_exactly_once() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    shop.item("moving", json!([]));
    shop.activity(&shop.coordinator, "working");
    for request in ["ask", "asked-again"] {
        let ask = route_http(
            shop.state.clone(),
            rpc_request(
                "/api/coordinatorWork",
                &shop.state.auth_token,
                json!({ "params": {
                    "projectId": shop.project, "sessionId": shop.coordinator, "op": "ask",
                    "item": "W1", "text": "Which region launches first?", "answers": "EU*,US",
                    "detail": "Both regions are ready. The one you pick opens tomorrow morning.",
                    "holds": true,
                } }),
            ),
            request.to_string(),
        )
        .await;
        assert_eq!(ask.response.status(), StatusCode::OK);
    }
    assert_eq!(rows(&shop, "needsInput"), (1, 1));
    let end = shop.activity(&shop.coordinator, "attention");
    assert_eq!(end["quietTurnEnd"], true);
    assert_eq!(rows(&shop, "needsInput").1, 1);
    assert_eq!(rows(&shop, "finished"), (0, 0));
}
