//! Workers whose coordinator is closed go under their project's main coordinator.

use super::*;
use crate::coordinators::{
    carry_coordinator_to_restored_session, insert_coordinator, link_remote_thread, link_thread,
    own_session_counts, read_thread, set_main_coordinator, threads_open_under, SessionKey,
};
use crate::presentation::build_presentation_session_delta;
use crate::previous_session_restore::{
    restore_previous_session_with_db, RestorePreviousSessionRequest,
};
use crate::server::left_workers_refresh::{remember_places, ClosingCoordinator};
use crate::server::open_conversation_http::PooledRestoreDb;

struct Fixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths);
        let db = open_gxserver_database(&state.paths).expect("db");
        let project = DomainRepository::new(&db, "S7k")
            .create_project(
                json!({ "name": "Garden", "path": temp.path() })
                    .as_object()
                    .expect("params"),
            )
            .expect("project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        Self {
            _temp: temp,
            state,
            project,
        }
    }

    fn db(&self) -> crate::storage::GxserverDatabase {
        open_gxserver_database(&self.state.paths).expect("db")
    }

    fn session(&self, title: &str) -> SessionKey {
        let db = self.db();
        let session = DomainRepository::new(&db, "S7k")
            .create_session(
                json!({
                    "agentId": "claude", "kind": "agent", "projectId": self.project,
                    "title": title, "lifecycleState": "sleeping",
                })
                .as_object()
                .expect("params"),
                true,
            )
            .expect("session");
        let id = session["sessionId"].as_str().expect("sessionId");
        (self.project.clone(), id.to_string())
    }

    fn coordinator(&self, title: &str) -> SessionKey {
        let key = self.session(title);
        insert_coordinator(&self.db(), &key.0, &key.1, "goal", "").expect("coordinator");
        key
    }

    /// The sessions whose rows were sent while `change` ran.
    fn sent_by(&self, change: impl FnOnce(&DomainRepository<'_>)) -> Vec<String> {
        let db = self.db();
        let mut events = self.state.event_hub.subscribe();
        change(&DomainRepository::new(&db, "S7k"));
        let mut sent = Vec::new();
        while let Ok(event) = events.try_recv() {
            let delta = &event["delta"];
            let id = delta
                .pointer("/session/sessionId")
                .or(delta.get("sessionId"));
            sent.extend(id.and_then(Value::as_str).map(str::to_string));
        }
        sent
    }

    fn send(&self, repository: &DomainRepository<'_>, key: &SessionKey) {
        let db = repository.connection();
        schedule_presentation_session_delta(&self.state, db, repository, &key.0, &key.1)
            .expect("delta");
    }

    /// Writes the lifecycle and sends the row, as a close or a wake does.
    fn set_lifecycle(&self, key: &SessionKey, lifecycle: &str) -> Vec<String> {
        self.sent_by(|repository| {
            repository
                .update_session_for_lifecycle(
                    json!({ "projectId": key.0, "sessionId": key.1, "lifecycleState": lifecycle })
                        .as_object()
                        .expect("params"),
                )
                .expect("lifecycle");
            self.send(repository, key);
        })
    }

    fn row(&self, key: &SessionKey) -> Value {
        let db = self.db();
        build_presentation_session_delta(&db, &DomainRepository::new(&db, "S7k"), &key.0, &key.1)
            .expect("delta")["session"]
            .clone()
    }

    /// The same session as a full snapshot has it.
    fn snapshot_row(&self, key: &SessionKey) -> Value {
        let mut snapshot = json!({ "sessions": [
            { "projectId": key.0, "sessionId": key.1, "lifecycleState": "sleeping" }
        ] });
        // Past the size where every row is looked up on its own.
        for index in 0..20 {
            let row = json!({ "projectId": key.0, "sessionId": format!("other-{index}") });
            snapshot["sessions"].as_array_mut().expect("rows").push(row);
        }
        let db = self.db();
        let repository = DomainRepository::new(&db, "S7k");
        crate::coordinators::insert_coordinator_presentation_payload(
            &mut snapshot,
            &db,
            &repository,
        );
        snapshot["sessions"][0].clone()
    }
}

fn shown_under(row: &Value) -> (&str, bool) {
    (
        row["coordinatorSessionId"].as_str().unwrap_or_default(),
        row["coordinatorStandsIn"] == json!(true),
    )
}

#[test]
fn a_worker_goes_under_the_main_coordinator_while_its_own_is_closed() {
    let fixture = Fixture::new();
    let main = fixture.coordinator("Main");
    let second = fixture.coordinator("Second");
    let closed = fixture.coordinator("Flow Layout");
    let worker = fixture.session("Reviewer");
    let db = fixture.db();
    let repository = DomainRepository::new(&db, "S7k");
    set_main_coordinator(&db, &repository, &main, None).expect("main");
    link_thread(&db, &worker.0, &worker.1, &closed.0, &closed.1, "task").expect("link");
    fixture.set_lifecycle(&closed, "sleeping");

    assert_eq!(
        shown_under(&fixture.row(&worker)),
        (closed.1.as_str(), false)
    );

    let sent = fixture.set_lifecycle(&closed, "stopped");
    assert!(sent.contains(&worker.1), "{sent:?}");
    for row in [fixture.row(&worker), fixture.snapshot_row(&worker)] {
        assert_eq!(shown_under(&row), (main.1.as_str(), true));
        assert_eq!(row["coordinatorRole"], json!("thread"));
    }
    // Only the row moved: closing the main coordinator does not close it.
    let link = read_thread(&db, &worker.0, &worker.1)
        .expect("read")
        .expect("thread");
    assert_eq!(link.coordinator_key(), closed);
    assert!(threads_open_under(&db, &repository, &main)
        .expect("open")
        .is_empty());
    // It is one row with its coordinator, which counts once.
    let listed = [main.clone(), second.clone(), worker.clone()];
    let counts = own_session_counts(&repository, &listed).expect("counts");
    assert_eq!(counts.get(&fixture.project), Some(&2));

    // A row that only says something new sends no worker again.
    let sent = fixture.set_lifecycle(&closed, "stopped");
    assert!(!sent.contains(&worker.1), "{sent:?}");

    // Another main coordinator takes it over.
    fixture.set_lifecycle(&second, "sleeping");
    set_main_coordinator(&db, &repository, &second, None).expect("second main");
    let sent = fixture.set_lifecycle(&second, "sleeping");
    assert!(sent.contains(&worker.1), "{sent:?}");
    assert_eq!(
        shown_under(&fixture.row(&worker)),
        (second.1.as_str(), true)
    );

    // Its own coordinator comes back and has it again.
    let sent = fixture.set_lifecycle(&closed, "sleeping");
    assert!(sent.contains(&worker.1), "{sent:?}");
    assert_eq!(
        shown_under(&fixture.row(&worker)),
        (closed.1.as_str(), false)
    );
}

#[test]
fn a_worker_stays_loose_without_a_coordinator_to_stand_in() {
    let fixture = Fixture::new();
    let closed = fixture.coordinator("Flow Layout");
    // The only open coordinator left is itself one of the closed one's workers.
    let lead = fixture.coordinator("Lead");
    let db = fixture.db();
    link_thread(&db, &lead.0, &lead.1, &closed.0, &closed.1, "task").expect("link");
    fixture.set_lifecycle(&closed, "stopped");
    assert_eq!(shown_under(&fixture.row(&lead)), (closed.1.as_str(), false));

    // A worker under it goes to it, never the other way round.
    let worker = fixture.session("Reviewer");
    link_thread(&db, &worker.0, &worker.1, &closed.0, &closed.1, "task").expect("link");
    assert_eq!(shown_under(&fixture.row(&worker)), (lead.1.as_str(), true));
}

#[test]
fn a_closed_coordinators_workers_on_other_computers_go_with_it() {
    let fixture = Fixture::new();
    let main = fixture.coordinator("Main");
    let closed = fixture.coordinator("Flow Layout");
    let db = fixture.db();
    let repository = DomainRepository::new(&db, "S7k");
    set_main_coordinator(&db, &repository, &main, None).expect("main");
    let away = ("S9z".to_string(), "P9".to_string(), "G9".to_string());
    link_remote_thread(&db, &away, &closed, "task", "Away").expect("link");
    fixture.set_lifecycle(&closed, "sleeping");
    assert_eq!(fixture.row(&main)["coordinatorRemoteThreads"], Value::Null);

    let sent = fixture.set_lifecycle(&closed, "stopped");
    assert!(sent.contains(&main.1), "{sent:?}");
    for row in [fixture.row(&main), fixture.snapshot_row(&main)] {
        let listed = &row["coordinatorRemoteThreads"][0];
        assert_eq!(listed["sessionId"], json!("G9"));
        assert_eq!(listed["coordinatorStandsIn"], json!(true));
    }
}

/// Restore makes a new session and moves the coordinator's record to it after its first row went out.
#[test]
fn a_restored_coordinator_takes_its_workers_back_under_its_new_session() {
    let fixture = Fixture::new();
    let main = fixture.coordinator("Main");
    let closed = fixture.coordinator("Flow Layout");
    let worker = fixture.session("Reviewer");
    let db = fixture.db();
    set_main_coordinator(&db, &DomainRepository::new(&db, "S7k"), &main, None).expect("main");
    link_thread(&db, &worker.0, &worker.1, &closed.0, &closed.1, "task").expect("link");
    let away = ("S9z".to_string(), "P9".to_string(), "G9".to_string());
    link_remote_thread(&db, &away, &closed, "task", "Away").expect("link");
    fixture.set_lifecycle(&closed, "sleeping");
    fixture.set_lifecycle(&closed, "stopped");
    assert_eq!(shown_under(&fixture.row(&worker)), (main.1.as_str(), true));

    let restored = fixture.session("Flow Layout");
    let sent = fixture.sent_by(|repository| {
        fixture.send(repository, &restored);
        carry_coordinator_to_restored_session(&db, &closed, &restored).expect("carry");
        fixture.send(repository, &restored);
    });
    assert!(sent.contains(&worker.1), "{sent:?}");
    assert!(sent.contains(&main.1), "{sent:?}");
    assert_eq!(
        shown_under(&fixture.row(&worker)),
        (restored.1.as_str(), false)
    );
    assert_eq!(fixture.row(&main)["coordinatorRemoteThreads"], Value::Null);
}

/// Its row first goes out before its link has moved over, so it is sent again with it.
#[test]
fn a_restored_worker_shows_under_the_main_coordinator_at_once() {
    let fixture = Fixture::new();
    let main = fixture.coordinator("Main");
    let closed = fixture.coordinator("Flow Layout");
    let worker = fixture.session("Reviewer");
    let db = fixture.db();
    set_main_coordinator(&db, &DomainRepository::new(&db, "S7k"), &main, None).expect("main");
    link_thread(&db, &worker.0, &worker.1, &closed.0, &closed.1, "task").expect("link");
    fixture.set_lifecycle(&worker, "stopped");
    fixture.set_lifecycle(&closed, "stopped");

    let mut events = fixture.state.event_hub.subscribe();
    let call = |path: &str, body: Value| -> Result<Value, DomainStateError> {
        match path {
            "/api/listPreviousSessions" => Ok(json!({ "results": [{
                "projectId": worker.0, "sessionId": worker.1, "title": "Reviewer",
                "agentId": "claude", "lifecycleState": "stopped",
            }] })),
            "/api/createSession" => {
                let db = fixture.db();
                let repository = DomainRepository::new(&db, "S7k");
                let session =
                    repository.create_session(body.as_object().expect("params"), false)?;
                let id = session["sessionId"]
                    .as_str()
                    .expect("sessionId")
                    .to_string();
                fixture.send(&repository, &(worker.0.clone(), id));
                Ok(json!({ "session": session }))
            }
            "/api/removeSession" => Ok(json!({})),
            other => panic!("unexpected call {other}"),
        }
    };
    let request = RestorePreviousSessionRequest {
        project_id: worker.0.clone(),
        session_id: worker.1.clone(),
        reason: "test".to_string(),
    };
    let db_access = PooledRestoreDb {
        state: &fixture.state,
    };
    let answer =
        restore_previous_session_with_db(&request, &db_access, true, &call).expect("restore");

    let mut last = Value::Null;
    while let Ok(event) = events.try_recv() {
        if event["delta"]["session"]["sessionId"] == answer["sessionId"] {
            last = event["delta"]["session"].clone();
        }
    }
    assert_eq!(shown_under(&last), (main.1.as_str(), true));
}

#[test]
fn closing_a_coordinator_moves_only_the_workers_that_stay_open() {
    let fixture = Fixture::new();
    let main = fixture.coordinator("Main");
    let closed = fixture.coordinator("Flow Layout");
    let closes = fixture.session("Closes");
    let stays = fixture.session("Stays");
    let db = fixture.db();
    let repository = DomainRepository::new(&db, "S7k");
    set_main_coordinator(&db, &repository, &main, None).expect("main");
    for worker in [&closes, &stays] {
        link_thread(&db, &worker.0, &worker.1, &closed.0, &closed.1, "task").expect("link");
    }
    remember_places(&fixture.state, &repository);

    let closing = ClosingCoordinator::start(&fixture.state, &closed.0).expect("closing");
    assert_eq!(
        fixture.set_lifecycle(&closed, "stopped"),
        [closed.1.clone()]
    );
    assert_eq!(
        fixture.set_lifecycle(&closes, "stopped"),
        [closes.1.clone()]
    );
    let sent = fixture.sent_by(|repository| closing.finish(&fixture.state, repository));
    assert_eq!(sent, [stays.1.clone()]);
}

#[test]
fn only_a_coordinators_change_sends_more_rows() {
    let fixture = Fixture::new();
    let main = fixture.coordinator("Main");
    let second = fixture.coordinator("Second");
    let closed = fixture.coordinator("Flow Layout");
    let worker = fixture.session("Reviewer");
    let db = fixture.db();
    let repository = DomainRepository::new(&db, "S7k");
    set_main_coordinator(&db, &repository, &main, None).expect("main");
    link_thread(&db, &worker.0, &worker.1, &closed.0, &closed.1, "task").expect("link");
    let away = ("S9z".to_string(), "P9".to_string(), "G9".to_string());
    link_remote_thread(&db, &away, &closed, "task", "Away").expect("link");
    fixture.set_lifecycle(&closed, "stopped");

    // After a start, the first row of a coordinator that did not change sends nothing more.
    *fixture.state.coordinator_places.lock().expect("places") = Default::default();
    remember_places(&fixture.state, &repository);
    for key in [&main, &second, &worker] {
        assert_eq!(fixture.set_lifecycle(key, "sleeping"), [key.1.clone()]);
    }

    // The main coordinator closes: the next one gets the crown and the workers here and away.
    let sent = fixture.set_lifecycle(&main, "stopped");
    assert!(
        sent.contains(&worker.1) && sent.contains(&second.1),
        "{sent:?}"
    );
    assert_eq!(
        shown_under(&fixture.row(&worker)),
        (second.1.as_str(), true)
    );
    let row = fixture.row(&second);
    assert_eq!(row["isMainCoordinator"], json!(true));
    assert_eq!(row["coordinatorRemoteThreads"][0]["sessionId"], json!("G9"));
}
