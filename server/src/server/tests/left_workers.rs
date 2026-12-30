//! Workers whose coordinator is closed go under their project's main coordinator.

use super::*;
use crate::coordinators::{
    insert_coordinator, link_remote_thread, link_thread, own_session_counts, read_thread,
    set_main_coordinator, threads_open_under, SessionKey,
};
use crate::presentation::build_presentation_session_delta;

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

    fn db(&self) -> rusqlite::Connection {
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

    /// Writes the lifecycle and sends the row, as a close or a restore does; answers the sessions
    /// whose rows were sent.
    fn set_lifecycle(&self, key: &SessionKey, lifecycle: &str) -> Vec<String> {
        let db = self.db();
        let repository = DomainRepository::new(&db, "S7k");
        let mut events = self.state.event_hub.subscribe();
        repository
            .update_session(
                json!({ "projectId": key.0, "sessionId": key.1, "lifecycleState": lifecycle })
                    .as_object()
                    .expect("params"),
            )
            .expect("lifecycle");
        schedule_presentation_session_delta(&self.state, &db, &repository, &key.0, &key.1)
            .expect("delta");
        let mut sent = Vec::new();
        while let Ok(event) = events.try_recv() {
            let event = serde_json::to_value(&event).expect("event");
            let delta = &event["delta"];
            let id = delta
                .pointer("/session/sessionId")
                .or(delta.get("sessionId"));
            sent.extend(id.and_then(Value::as_str).map(str::to_string));
        }
        sent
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
        assert_eq!(row["coordinatorRemoteThreads"][0]["sessionId"], json!("G9"));
    }
}
