//! When a coordinator's ended turn says Finished (W1663, asked for several times): never while a
//! worker runs, whatever questions are open, once when the last one is done, and for the user's own
//! message. A question rings once by itself. The rule is `quiet_coordinator_turn_end` in
//! server/src/coordinators/quiet_turn_end.rs.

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

    /// `attention` is a finished turn, `waits` one that stopped at an approval.
    fn activity(&self, session: &str, activity: &str) -> Value {
        let mut params = json!({
            "projectId": self.project, "sessionId": session, "agentName": "claude",
            "activity": if activity == "waits" { "attention" } else { activity },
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

    /// One turn of the coordinator that `asked` opened; whether its end says Finished.
    fn turn(&self, asked: &str) -> bool {
        self.turn_with(asked, 0)
    }

    /// The same with `calls` rows of work between the message and the answer.
    fn turn_with(&self, asked: &str, calls: usize) -> bool {
        self.activity(&self.coordinator, "working");
        self.chat(asked, calls);
        self.turn_ends()
    }

    /// The worker works and ends between two turns of the coordinator, as the supervisor keeps it.
    fn worker_worked_unseen(&self) {
        self.activity(&self.worker, "working");
        let db = open_gxserver_database(&self.state.paths).expect("db");
        crate::coordinators::set_thread_observed_working(&db, &self.project, &self.worker)
            .expect("seen");
        self.activity(&self.worker, "attention");
        crate::coordinators::clear_thread_observed_working(&db, &self.project, &self.worker)
            .expect("reported");
    }

    fn turn_ends(&self) -> bool {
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
            "INSERT INTO coordinator_work_items(coordinatorProjectId, coordinatorSessionId, itemNumber, title, status, waitsJson, threadsJson, createdAt, updatedAt) \
             VALUES (?1, ?2, 1, 'Billing', ?3, ?4, ?5, '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
            rusqlite::params![
                self.project,
                self.coordinator,
                status,
                waits.to_string(),
                json!([{ "serverId": "", "projectId": self.project, "sessionId": self.worker }])
                    .to_string()
            ],
        );
    }

    /// The coordinator's chat, written now: a message, `calls` rows of work, and the answer.
    fn chat(&self, asked: &str, calls: usize) {
        let path = self.state.paths.home_dir.join("coordinator.jsonl");
        std::fs::create_dir_all(&self.state.paths.home_dir).expect("home");
        let at = crate::presentation::now_iso();
        let says = |id: String, text: &str, stop: &str| {
            json!({ "type": "assistant", "uuid": id, "timestamp": at,
                "message": { "id": id, "role": "assistant", "stop_reason": stop,
                    "content": [{ "type": "text", "text": text }] } })
        };
        let mut rows = vec![json!({ "type": "user", "uuid": "u1", "timestamp": at,
            "message": { "role": "user", "content": asked } })];
        rows.extend((0..calls).map(|at| says(format!("w{at}"), "Looking.", "tool_use")));
        rows.push(says(
            "a1".into(),
            "Two of three checks are done.",
            "end_turn",
        ));
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        std::fs::write(&path, text).expect("transcript");
        self.setting(&self.coordinator, "agentSessionPath", json!(path));
    }

    async fn ask(&self, asker: &str, request: &str) {
        let ask = route_http(
            self.state.clone(),
            rpc_request(
                "/api/coordinatorWork",
                &self.state.auth_token,
                json!({ "params": {
                    "projectId": self.project, "sessionId": asker, "op": "ask",
                    "item": "W1", "text": "Which region launches first?", "answers": "EU*,US",
                    "detail": DETAIL,
                    "holds": true,
                } }),
            ),
            request.to_string(),
        )
        .await;
        assert_eq!(ask.response.status(), StatusCode::OK);
    }
}

/// Long enough for `item ask`, which refuses a short one.
const DETAIL: &str = "Both are ready to go. The one you pick starts tomorrow morning, the other stays as a spare. I recommend the first one, because it is cheaper and easy to undo; the second one takes a day longer.";
const REPORT: &str = "<ghostex-system>\nA thread finished.\n</ghostex-system>";
const MINE: &str = "How is it going?";

/// The user's case: an open question switched the quiet rule off, and every turn after it rang.
#[tokio::test(flavor = "multi_thread")]
async fn ten_turns_with_a_working_thread_and_an_open_question_stay_quiet() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    for turn in 0..10 {
        if turn == 4 {
            shop.asks_a_question();
        }
        assert!(
            !shop.turn(if turn % 2 == 0 { REPORT } else { MINE }),
            "{turn}"
        );
    }
    assert_eq!(rows(&shop, "finished"), (0, 0));
    assert_eq!(rows(&shop, "needsInput"), (0, 0));
}

/// The last report is a turn nobody but Ghostex started, and it is the one that says all is done.
/// Reports after it, of a worker that ended at the same time or of a timer, say nothing.
#[tokio::test(flavor = "multi_thread")]
async fn all_done_is_said_once() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(MINE));
    shop.activity(&shop.worker, "attention");
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
    assert_eq!(rows(&shop, "finished").1, 1);
    // Work again, and again one word at its end.
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    shop.activity(&shop.worker, "attention");
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

/// A worker that waits for the user's approval has not ended: reports say nothing, the user's own
/// message is answered aloud, and all done comes once it really is.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_waits_for_the_user_is_not_done() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    shop.activity(&shop.worker, "waits");
    assert!(!shop.turn(REPORT));
    assert!(shop.turn(MINE));
    shop.activity(&shop.worker, "working");
    shop.activity(&shop.worker, "attention");
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

/// A worker asks on the board and ends its turn: the question is the one alert. The answer goes to the
/// worker alone, so the coordinator ends no turn while it works again, and all done still comes.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_asked_is_not_done_until_its_answer_is_worked_off() {
    let shop = Shop::new();
    shop.item("moving", json!([]));
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    shop.ask(&shop.worker, "ask").await;
    shop.activity(&shop.worker, "attention");
    assert_eq!(rows(&shop, "needsInput"), (1, 1));
    assert!(!shop.turn(REPORT));
    assert_eq!(rows(&shop, "needsInput").1, 1);
    assert_eq!(rows(&shop, "finished"), (0, 0));
    // The user writes to the coordinator meanwhile, which says Finished and takes the note with it.
    crate::coordinators::note_work_items_written();
    shop.sql(
        "UPDATE coordinator_work_items SET asksJson = json_set(asksJson, '$[0].settledAt', '2099-01-01T00:00:00.000Z')",
        [],
    );
    assert!(shop.turn(MINE));
    assert!(!shop.turn(REPORT));
    shop.worker_worked_unseen();
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

/// A stuck worker is its coordinator's to heal: it does not silence the user's answers for good, and
/// it is not done either.
#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_worker_neither_runs_nor_is_done() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(MINE));
    let stuck = |quiet| {
        crate::coordinators::set_session_quiet_for_test(
            crate::coordinators::QuietOwner::Threads,
            (shop.project.clone(), shop.worker.clone()),
            quiet,
        )
    };
    stuck(Some(crate::coordinators::SessionQuiet {
        last_output_at: None,
        quiet_since: 1,
        stalled: true,
        stuck: true,
    }));
    assert!(!shop.turn(REPORT));
    assert!(shop.turn(MINE));
    stuck(None);
    shop.activity(&shop.worker, "attention");
    assert!(shop.turn(REPORT));
}

#[tokio::test(flavor = "multi_thread")]
async fn without_workers_only_the_users_own_message_finishes() {
    let shop = Shop::new();
    shop.sql("DELETE FROM coordinator_threads", []);
    assert!(!shop.turn(REPORT));
    assert!(shop.turn(MINE));
    // A question that is still open changes nothing about either.
    shop.asks_a_question();
    assert!(!shop.turn(REPORT));
    assert!(shop.turn(MINE));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_that_is_no_coordinator_finishes_as_before() {
    let shop = Shop::new();
    shop.sql("DELETE FROM coordinator_threads", []);
    shop.sql("DELETE FROM coordinators", []);
    shop.asks_a_question();
    assert!(shop.turn(REPORT));
}

/// A date, a weekly item, an item on hold: none of them may silence the coordinator for good.
#[tokio::test(flavor = "multi_thread")]
async fn items_that_wait_do_not_hold_finished_back() {
    let since = "2026-12-30T12:00:00.000Z";
    for waits in [
        json!([{ "on": "date", "until": "2099-01-01", "since": since }]),
        json!([{ "on": "date", "until": "2099-01-01", "every": "7d", "since": since }]),
        json!([]),
    ] {
        let shop = Shop::new();
        shop.item("waiting", waits.clone());
        assert!(shop.turn(MINE), "{waits}");
        shop.activity(&shop.worker, "working");
        assert!(!shop.turn(REPORT), "{waits}");
        shop.activity(&shop.worker, "attention");
        assert!(shop.turn(REPORT), "{waits}");
    }
}

/// A worker that ended its turn and left a dev server running is done.
#[tokio::test(flavor = "multi_thread")]
async fn a_dev_server_left_running_does_not_hold_finished_back() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    shop.setting(
        &shop.worker,
        "agentActivity.backgroundOnlySince",
        json!(crate::presentation::now_iso()),
    );
    assert!(shop.turn(REPORT));
}

/// Right after a start the hooks read idle and the supervisor has not looked at the threads yet.
/// What was still to be said is in the database.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_neither_loses_nor_invents_all_done() {
    let shop = Shop::new();
    shop.sql("UPDATE coordinator_threads SET observedWorking = 1", []);
    crate::coordinators::note_coordinator_threads_written();
    assert!(!shop.turn(REPORT));
    shop.sql("UPDATE coordinator_threads SET observedWorking = 0", []);
    crate::coordinators::note_coordinator_threads_written();
    let (home, paths) = (&shop._home, shop.state.paths.clone());
    let again = Shop {
        state: test_app_state(paths),
        _home: tempfile::tempdir_in(home.path()).expect("folder"),
        project: shop.project.clone(),
        coordinator: shop.coordinator.clone(),
        worker: shop.worker.clone(),
    };
    assert!(again.turn(REPORT));
    assert!(!again.turn(REPORT));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_on_another_computer_counts() {
    let shop = Shop::new();
    shop.sql(
        "INSERT INTO coordinator_remote_threads(serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt) \
         VALUES ('S9zzz', 'P9', 'G9', ?1, ?2, 'Mac tests', 'Mac tests', 'working', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
        rusqlite::params![shop.project, shop.coordinator],
    );
    crate::coordinators::note_remote_threads_written();
    assert!(!shop.turn(MINE));
    let sees = |working: bool, state: &str| {
        let db = open_gxserver_database(&shop.state.paths).expect("db");
        let key = ("S9zzz".to_string(), "P9".to_string(), "G9".to_string());
        crate::coordinators::record_remote_thread_progress(&db, &key, working, state)
            .expect("seen");
    };
    sees(true, "waiting");
    assert!(!shop.turn(REPORT));
    sees(false, "finished");
    assert!(shop.turn(REPORT));
    // It works and ends between two turns.
    sees(true, "working");
    sees(false, "finished");
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

/// Whose turn it was cannot be told: the message stands more than 400 rows back, the file still ends
/// at the turn before, or there is none. Then it is the user's.
#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_cannot_be_told_is_the_users() {
    let shop = Shop::new();
    assert!(shop.turn_with(MINE, 450), "a long turn");
    shop.activity(&shop.coordinator, "working");
    std::thread::sleep(Duration::from_millis(5));
    shop.chat(REPORT, 0);
    assert!(!shop.turn_ends());
    std::thread::sleep(Duration::from_millis(5));
    shop.activity(&shop.coordinator, "working");
    assert!(shop.turn_ends(), "the file ends at the turn before");
    shop.setting(&shop.coordinator, "agentSessionPath", Value::Null);
    std::fs::remove_file(shop.state.paths.home_dir.join("coordinator.jsonl")).expect("file");
    shop.activity(&shop.coordinator, "working");
    assert!(shop.turn_ends(), "no file");
}

/// While workers run, the answer to the user is listed, already read: nothing rings for it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_to_the_user_is_listed_without_an_alert() {
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    assert_eq!(rows(&shop, "custom"), (0, 0));
    assert!(!shop.turn(MINE));
    assert_eq!(rows(&shop, "custom"), (0, 1));
    // One that cannot be told is listed too, and the same words are not listed twice.
    assert!(!shop.turn_with(MINE, 450));
    assert_eq!(rows(&shop, "custom"), (0, 1));
    assert_eq!(rows(&shop, "finished"), (0, 0));
}

/// The coordinator's own ask rings when it is asked, and the end of that turn adds nothing: with a
/// worker running, in the user's turn without one, and in the turn that would say all is done.
#[tokio::test(flavor = "multi_thread")]
async fn a_coordinators_own_ask_rings_exactly_once() {
    for (worker, opened_by) in [(true, REPORT), (false, MINE), (false, REPORT)] {
        let shop = Shop::new();
        shop.item("moving", json!([]));
        shop.activity(&shop.worker, "working");
        assert!(!shop.turn(REPORT));
        if !worker {
            shop.activity(&shop.worker, "attention");
        }
        shop.activity(&shop.coordinator, "working");
        shop.ask(&shop.coordinator, "ask").await;
        shop.ask(&shop.coordinator, "asked-again").await;
        assert_eq!(rows(&shop, "needsInput"), (1, 1));
        shop.chat(opened_by, 0);
        assert!(!shop.turn_ends(), "{worker} {opened_by}");
        assert_eq!(rows(&shop, "needsInput").1, 1);
        assert_eq!(rows(&shop, "finished"), (0, 0));
        assert!(!shop.turn_ends(), "a second signal of the same end");
        // Answering the user in the next turn is news again.
        assert_eq!(shop.turn(MINE), !worker);
    }
}

/// Two rounds of quiet, so the coordinator heard of it one round ago.
fn quiet_since() -> i64 {
    chrono::Utc::now().timestamp_millis() - 2 * crate::coordinators::quiet_round_ms()
}

fn mark(shop: &Shop, owner: crate::coordinators::QuietOwner, stuck: bool) {
    crate::coordinators::set_session_quiet_for_test(
        owner,
        (shop.project.clone(), shop.worker.clone()),
        stuck.then(|| crate::coordinators::SessionQuiet {
            last_output_at: None,
            quiet_since: quiet_since(),
            stalled: true,
            stuck: true,
        }),
    );
}

fn stuck(shop: &Shop, stuck: bool) {
    mark(shop, crate::coordinators::QuietOwner::Threads, stuck);
}

fn tell(shop: &Shop) {
    crate::notification_feed::tell_of_stuck_workers(
        &shop.state,
        &(shop.project.clone(), shop.coordinator.clone()),
    );
}

/// A worker stays stuck and the coordinator ends without asking: one alert that names it, however
/// many turns follow, read again once the worker moves.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_stays_stuck_alerts_once() {
    let shop = Shop::new();
    let tell = || tell(&shop);
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    tell();
    assert_eq!(rows(&shop, "needsInput"), (0, 0), "it works");
    stuck(&shop, true);
    shop.activity(&shop.coordinator, "working");
    tell();
    assert_eq!(
        rows(&shop, "needsInput"),
        (0, 0),
        "its coordinator is still at it"
    );
    shop.chat(REPORT, 0);
    assert!(!shop.turn_ends());
    tell();
    tell();
    assert!(!shop.turn(REPORT));
    tell();
    assert_eq!(rows(&shop, "needsInput").1, 1);
    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let body: String = db
        .query_row(
            "SELECT body FROM notification_feed WHERE kind = 'needsInput'",
            [],
            |row| row.get(0),
        )
        .expect("row");
    assert!(body.contains("Billing Worker"), "{body}");
    stuck(&shop, false);
    let worker = (String::new(), shop.project.clone(), shop.worker.clone());
    crate::notification_feed::stuck_worker_moves(&shop.state, &db, &worker);
    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    stuck(&shop, true);
    tell();
    assert_eq!(
        rows(&shop, "needsInput"),
        (0, 1),
        "never again for this worker"
    );
    stuck(&shop, false);
}

/// The coordinator asked the user about the worker after it heard: that was the alert. A question
/// from before it knew is about something else.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_question_about_the_stuck_worker_replaces_its_alert() {
    for (asked, alerts) in [("now", 1), ("before it knew", 2)] {
        let shop = Shop::new();
        shop.item("moving", json!([]));
        shop.activity(&shop.worker, "working");
        shop.ask(&shop.coordinator, "ask").await;
        if asked != "now" {
            let round = chrono::Duration::milliseconds(crate::coordinators::quiet_round_ms());
            let at = (chrono::Utc::now() - round * 3 / 2).to_rfc3339();
            shop.sql(
                "UPDATE coordinator_work_items SET asksJson = json_set(asksJson, '$[0].askedAt', ?1)",
                [at],
            );
        }
        stuck(&shop, true);
        assert!(!shop.turn(REPORT));
        tell(&shop);
        assert_eq!(rows(&shop, "needsInput").1, alerts, "{asked}");
        stuck(&shop, false);
    }
}

/// A failed run leaves an open item and needs one alert even with worker notifications off.
#[tokio::test(flavor = "multi_thread")]
async fn a_failed_worker_holds_finished_until_its_item_is_closed() {
    let shop = Shop::new();
    shop.item("moving", json!([]));
    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    shop.activity(&shop.worker, "idle");

    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let repository = DomainRepository::new(&db, shop.state.metadata.server_id.as_str());
    crate::accounts::api_errors::announce_failed_turn(
        &shop.state,
        &repository,
        &shop.project,
        &shop.worker,
    )
    .expect("failed run");

    assert!(!shop.turn(REPORT));
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));
    assert!(shop.turn(MINE));
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput").1, 1);

    shop.sql(
        "UPDATE coordinator_work_items SET status = 'finished', finishedAt = ?1",
        [crate::presentation::now_iso()],
    );
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_worker_on_a_recurring_item_holds_finished_while_it_is_active_or_due() {
    let shop = Shop::new();
    let future = json!([{ "on": "date", "until": "2099-01-01", "every": "7d" }]);
    shop.item("waiting", future.clone());
    let response = route_http(
        shop.state.clone(),
        rpc_request(
            "/api/coordinatorWork",
            &shop.state.auth_token,
            json!({ "params": {
                "projectId": shop.project, "sessionId": shop.coordinator,
                "op": "now", "item": "W1", "text": "Checking billing.",
            } }),
        ),
        "start-recurring-work".to_string(),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);

    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let repository = DomainRepository::new(&db, shop.state.metadata.server_id.as_str());
    let coordinator = (shop.project.clone(), shop.coordinator.clone());
    let items = crate::coordinators::list_work_items(&db, &coordinator).expect("items");
    assert_eq!(items[0].status, "moving");
    assert_eq!(items[0].waits[0].every, "7d");
    crate::accounts::api_errors::announce_failed_turn(
        &shop.state,
        &repository,
        &shop.project,
        &shop.worker,
    )
    .expect("failed run");

    assert!(!shop.turn(REPORT));
    tell(&shop);
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));

    let due = json!([{ "on": "date", "until": "2026-01-01", "every": "7d" }]);
    shop.sql(
        "UPDATE coordinator_work_items SET status = 'waiting', waitsJson = ?1",
        [due.to_string()],
    );
    assert!(!shop.turn(REPORT));
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));

    shop.sql(
        "UPDATE coordinator_work_items SET waitsJson = ?1",
        [future.to_string()],
    );
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

#[tokio::test(flavor = "multi_thread")]
async fn settling_a_transferred_workers_old_alert_keeps_the_new_alert_unread() {
    let shop = Shop::new();
    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let repository = DomainRepository::new(&db, shop.state.metadata.server_id.as_str());
    crate::accounts::api_errors::announce_failed_turn(
        &shop.state,
        &repository,
        &shop.project,
        &shop.worker,
    )
    .expect("failed run");
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));

    let new_coordinator = repository
        .create_session(
            json!({
                "projectId": shop.project, "kind": "agent", "agentId": "claude",
                "title": "New coordinator", "lifecycleState": "running",
                "runtimeSettings": { "agentName": "claude" },
            })
            .as_object()
            .expect("session"),
            false,
        )
        .expect("create session");
    let new_id = new_coordinator["sessionId"].as_str().expect("id");
    let new_owner = (shop.project.clone(), new_id.to_string());
    crate::coordinators::insert_coordinator(&db, &shop.project, new_id, "New rollout", "")
        .expect("insert new coordinator");
    crate::coordinators::mark_coordinator_v2(&db, &new_owner).expect("v2");
    crate::coordinators::link_thread(
        &db,
        &shop.project,
        &shop.worker,
        &shop.project,
        new_id,
        "Billing",
    )
    .expect("transfer worker");
    crate::notification_feed::tell_of_stuck_workers(&shop.state, &new_owner);
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);

    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    let unread: u32 = db.query_row(
        "SELECT COUNT(*) FROM notification_feed WHERE sessionId = ?1 AND kind = 'needsInput' AND readAt IS NULL",
        [new_id], |row| row.get(0),
    ).expect("unread alert");
    assert_eq!(unread, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unassigned_failed_worker_can_be_resolved() {
    let shop = Shop::new();
    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let repository = DomainRepository::new(&db, shop.state.metadata.server_id.as_str());
    crate::accounts::api_errors::announce_failed_turn(
        &shop.state,
        &repository,
        &shop.project,
        &shop.worker,
    )
    .expect("failed run");
    assert!(!shop.turn(REPORT));
    crate::coordinators::set_thread_resolved(&db, &shop.project, &shop.worker, true)
        .expect("resolved");
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_short_successful_retry_ends_the_failure_and_can_report() {
    let shop = Shop::new();
    shop.setting(
        &shop.worker,
        "accountRecovery",
        json!({
            "status": "resumed",
            "trigger": "streamError",
            "failureNotifiedAt": "2026-12-30T12:00:00.000Z",
        }),
    );
    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let repository = DomainRepository::new(&db, shop.state.metadata.server_id.as_str());
    let worker = || {
        repository
            .get_session(&shop.project, &shop.worker)
            .expect("db")
            .expect("worker")
    };
    let wait = crate::coordinators::waiting_prompt(&worker()).expect("failed run");
    crate::coordinators::record_thread_report(
        &db,
        &shop.project,
        &shop.worker,
        None,
        Some(&wait.key),
    )
    .expect("reported failure");
    assert!(!shop.turn(REPORT));
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));

    shop.activity(&shop.worker, "working");
    assert!(!shop.turn(REPORT));
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(
        rows(&shop, "needsInput"),
        (1, 1),
        "the alert stays during a retry"
    );
    shop.activity(&shop.worker, "idle");
    assert!(!shop.turn(REPORT));
    tell(&shop);
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(
        rows(&shop, "needsInput"),
        (1, 1),
        "a failed retry leaves the same alert"
    );

    shop.activity(&shop.worker, "working");
    // A title first puts the worker in attention. Its Stop then confirms the retry succeeded.
    shop.activity(&shop.worker, "waits");
    shop.activity(&shop.worker, "attention");
    assert!(crate::accounts::api_errors::failed_turn_since(&worker()).is_none());
    assert!(crate::coordinators::waiting_prompt(&worker()).is_none());
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_worker_on_another_computer_alerts_and_can_be_resolved() {
    let shop = Shop::new();
    let key = (
        format!("S{}", uuid::Uuid::new_v4().simple()),
        "P9".to_string(),
        "G9".to_string(),
    );
    shop.sql(
        "INSERT INTO coordinator_remote_threads(serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt)
         VALUES (?3, ?4, ?5, ?1, ?2, 'Mac tests', 'Mac tests', 'waiting', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
        rusqlite::params![shop.project, shop.coordinator, key.0, key.1, key.2],
    );
    crate::coordinators::note_remote_threads_written();
    let read = |since: &str| {
        crate::coordinators::peer_read(
            (key.1.clone(), key.2.clone()),
            &json!({
                "projectId": key.1,
                "sessionId": key.2,
                "lifecycleState": "running",
                "runtimeSettings": {
                    "agentName": "claude",
                    "accountRecovery": { "failureNotifiedAt": since },
                },
            }),
        )
    };
    let first = read("2026-12-30T12:00:00.000Z");
    let second = read("2026-12-30T12:05:00.000Z");
    let report_key = |read: &Value| {
        crate::server::coordinator_remote_runtime::wait_without_prompt(None, true, Some(read))
            .expect("failure report")
            .0
    };
    assert_ne!(report_key(&first), report_key(&second));
    crate::coordinators::note_remote_thread_read(&key, Some(first));
    assert!(!shop.turn(REPORT));
    tell(&shop);
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));
    assert!(shop.turn(MINE));

    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let repository = DomainRepository::new(&db, shop.state.metadata.server_id.as_str());
    crate::coordinators::record_remote_thread_report(
        &db,
        &key,
        Some("failed:2026-12-30T12:00:00.000Z"),
        None,
        "It stopped on an error.",
    )
    .expect("reported failure");
    crate::coordinators::note_remote_thread_read(&key, None);
    crate::coordinators::record_remote_thread_progress(&db, &key, false, "unreachable")
        .expect("peer offline");
    assert!(
        !shop.turn(REPORT),
        "the stored failure holds without a cached read"
    );
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));

    crate::coordinators::record_remote_thread_progress(&db, &key, true, "working")
        .expect("worker retrying");
    crate::coordinators::note_remote_thread_read(&key, None);
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));
    crate::coordinators::record_remote_thread_progress(&db, &key, false, "finished")
        .expect("worker finished");
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(
        rows(&shop, "needsInput"),
        (1, 1),
        "waiting for the other computer's read"
    );
    crate::coordinators::note_remote_thread_read(&key, Some(json!({ "state": "finished" })));
    crate::notification_feed::read_settled_worker_failures(&shop.state, &repository);
    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    assert!(shop.turn(REPORT));
    assert!(!shop.turn(REPORT));
}

/// Ghostex's restarts gave up on the worker: that has alerted by itself.
#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_could_not_restart_adds_no_second_alert() {
    use crate::coordinators::QuietOwner;
    let shop = Shop::new();
    shop.activity(&shop.worker, "working");
    mark(&shop, QuietOwner::Heal, true);
    stuck(&shop, true);
    assert!(!shop.turn(REPORT));
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput"), (0, 0));
    stuck(&shop, false);
    mark(&shop, QuietOwner::Heal, false);
}

/// A stuck worker on another computer neither silences the user's answers nor is done, and alerts
/// once as well.
#[tokio::test(flavor = "multi_thread")]
async fn a_stuck_worker_on_another_computer_counts_as_stuck() {
    let shop = Shop::new();
    let server = format!("S{}", uuid::Uuid::new_v4().simple());
    shop.sql(
        "INSERT INTO coordinator_remote_threads(serverId, projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, title, lastState, createdAt, updatedAt) \
         VALUES (?3, 'P9', 'G9', ?1, ?2, 'Mac tests', 'Mac tests', 'working', '2026-12-30T12:00:00.000Z', '2026-12-30T12:00:00.000Z')",
        rusqlite::params![shop.project, shop.coordinator, server],
    );
    crate::coordinators::note_remote_threads_written();
    assert!(!shop.turn(MINE));
    let key = (server, "P9".to_string(), "G9".to_string());
    crate::coordinators::note_remote_stuck(&key, Some(quiet_since()));
    assert!(!shop.turn(REPORT));
    assert!(shop.turn(MINE));
    shop.activity(&shop.coordinator, "working");
    shop.chat(REPORT, 0);
    assert!(!shop.turn_ends());
    // Out of reach, or waiting, it is not known to be stuck; what it was doing is not done either.
    let db = open_gxserver_database(&shop.state.paths).expect("db");
    let reads = |state: &str| {
        crate::coordinators::record_remote_thread_progress(&db, &key, true, state).expect("seen")
    };
    for state in ["unreachable", "waiting"] {
        reads(state);
        tell(&shop);
        assert_eq!(rows(&shop, "needsInput"), (0, 0), "{state}");
        assert!(!shop.turn(REPORT), "{state}");
    }
    reads("working");
    tell(&shop);
    tell(&shop);
    assert_eq!(rows(&shop, "needsInput"), (1, 1));
    // Resolved, nobody looks at it any more: the next look forgets it and reads its row.
    shop.sql(
        "UPDATE coordinator_remote_threads SET resolvedAt = '2026-12-31T00:00:00.000Z'",
        [],
    );
    crate::coordinators::note_remote_threads_written();
    crate::server::coordinator_remote_runtime::open_remote_threads_by_computer(&shop.state);
    assert_eq!(rows(&shop, "needsInput"), (0, 1));
    assert!(!crate::coordinators::note_remote_stuck(&key, None));
}
