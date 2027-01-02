use super::*;

const KEY: (&str, &str) = ("P1", "G1");
const SENT: &str = "2026-12-30T10:00:00Z";
const SEEN: &str = "2026-12-30T11:00:00Z";

fn database() -> Connection {
    let mut db = Connection::open_in_memory().expect("db");
    crate::storage::run_gxserver_migrations(&mut db).expect("migrations");
    db
}

fn status(id: &str) -> StatusNote {
    StatusNote {
        id: id.into(),
        title: "The door opens".into(),
        thread: "Doors".into(),
        thread_ref: "P1:G5".into(),
        sent_at: SENT.into(),
        ..StatusNote::default()
    }
}

fn kept(db: &Connection) -> Vec<(String, String, String)> {
    read_stored(db, KEY.0, KEY.1)
        .expect("read")
        .into_iter()
        .map(|it| (it.id, it.place, it.outcome))
        .collect()
}

fn row(id: &str, place: &str, outcome: &str) -> (String, String, String) {
    (id.into(), place.into(), outcome.into())
}

/// The Inbox lets a seen status go after a day; the chat keeps its card.
#[test]
fn a_seen_status_stays_after_the_inbox_let_it_go() {
    let db = database();
    note_statuses(&db, KEY, &[status("S1")]).unwrap();
    assert_eq!(kept(&db), [row("S1", "finished", "")]);
    let mut seen = status("S1");
    seen.seen_at = SEEN.into();
    note_statuses(&db, KEY, &[seen]).unwrap();
    note_statuses(&db, KEY, &[]).unwrap();
    assert_eq!(kept(&db), [row("S1", "finished", "seen")]);
}

#[test]
fn a_status_taken_back_while_it_waited_leaves_nothing() {
    let db = database();
    note_statuses(&db, KEY, &[status("S1"), status("S2")]).unwrap();
    note_statuses(&db, KEY, &[status("S2")]).unwrap();
    assert_eq!(kept(&db), [row("S2", "finished", "")]);
}

#[test]
fn review_work_keeps_its_place_once_it_is_merged() {
    let db = database();
    let mut waits = status("S1");
    waits.review_why = "notMerged".into();
    note_statuses(&db, KEY, &[waits]).unwrap();
    assert_eq!(kept(&db), [row("S1", "review", "")]);
    note_statuses(&db, KEY, &[status("S1")]).unwrap();
    assert_eq!(kept(&db), [row("S1", "review", "merged")]);
}

/// Each chat has its own, and a restored one takes them along.
#[test]
fn they_follow_the_chat_they_belong_to() {
    let db = database();
    note_statuses(&db, KEY, &[status("S1")]).unwrap();
    note_statuses(&db, ("P1", "G2"), &[]).unwrap();
    assert_eq!(kept(&db).len(), 1);
    let key = |id: &str| ("P1".to_string(), id.to_string());
    carry_to_restored_session(&db, &key("G1"), &key("G9")).unwrap();
    assert!(kept(&db).is_empty());
    assert_eq!(read_stored(&db, "P1", "G9").unwrap().len(), 1);
}

#[test]
fn only_the_newest_are_kept() {
    let db = database();
    for at in 0..KEPT + 5 {
        note_approval(&db, KEY, &thread(""), "k1", "Allow it?", "Allow", at).unwrap();
    }
    let stored = read_stored(&db, KEY.0, KEY.1).unwrap();
    assert_eq!(stored.len() as i64, KEPT);
    assert_eq!(stored.first().map(|it| it.at_ms), Some(5));
}

fn thread(server: &str) -> WorkThread {
    WorkThread {
        server_id: server.into(),
        project_id: "P1".into(),
        session_id: "G5".into(),
    }
}

/// Threads of two computers can have the same project and session ids.
#[test]
fn a_thread_on_another_computer_keeps_its_own_name() {
    let db = database();
    db.execute(
        "INSERT INTO coordinator_remote_threads (serverId, projectId, sessionId, \
         coordinatorProjectId, coordinatorSessionId, title, createdAt, updatedAt) \
         VALUES ('S2', 'P1', 'G5', 'P1', 'G1', 'The other one', '', '')",
        [],
    )
    .unwrap();
    note_approval(&db, KEY, &thread(""), "k1", "Allow it?", "Allow", 1).unwrap();
    note_approval(&db, KEY, &thread("S2"), "k1", "Allow it?", "Allow", 1).unwrap();
    let sent: Vec<_> = read_stored(&db, KEY.0, KEY.1)
        .unwrap()
        .into_iter()
        .map(|it| (it.thread_ref, it.thread))
        .collect();
    assert_eq!(sent.len(), 2);
    assert!(sent.contains(&("P1:G5".into(), String::new())));
    assert!(sent.contains(&("S2:P1:G5".into(), "The other one".into())));
}

/// Without it the name over its card opens nothing.
#[test]
fn a_suggestion_names_the_thread_that_sent_it() {
    let db = database();
    let mut record = crate::session_needs_you::NeedsYouRecord::default();
    record
        .add_status_with_kind("Bug: The menu fails", "", "Doors", SENT, "suggestion")
        .unwrap();
    record.statuses[0].reported_by = vec![serde_json::from_value(
        serde_json::json!({ "session": "P1:G5", "name": "Doors", "at": SENT }),
    )
    .unwrap()];
    note_statuses(&db, KEY, &record.statuses).unwrap();
    let stored = read_stored(&db, KEY.0, KEY.1).unwrap();
    assert_eq!(stored[0].place, "suggestions");
    assert_eq!(stored[0].thread_ref, "P1:G5");
}

/// A closed thread is in no app's list, so its logo comes from here.
#[test]
fn what_a_closed_thread_sent_keeps_its_agent() {
    let db = database();
    db.execute_batch(
        "INSERT INTO projects (projectId, name, path, createdAt, updatedAt) \
         VALUES ('P1', 'Doors', '/doors', '', ''); \
         INSERT INTO sessions (projectId, sessionId, kind, title, lifecycleState, providerStateJson, \
                               zmxName, agentId, launchSettingsJson, createdAt, updatedAt) \
         VALUES ('P1', 'G5', 'agent', 'Doors', 'stopped', '{}', 'z5', 'custom-claude-7-x1', \
                 '{\"icon\":\"claude\"}', '', ''), \
                ('P1', 'G6', 'agent', 'Doors', 'stopped', '{}', 'z6', 'codex', '{}', '', '');",
    )
    .unwrap();
    assert_eq!(agent_of(&db, "P1:G5").unwrap(), "claude");
    assert_eq!(agent_of(&db, "P1:G6").unwrap(), "codex");
    assert_eq!(agent_of(&db, "P1:G7").unwrap(), "");
    note_statuses(&db, KEY, &[status("S1")]).unwrap();
    db.execute("DELETE FROM sessions", []).unwrap();
    note_statuses(&db, KEY, &[status("S1")]).unwrap();
    assert_eq!(read_stored(&db, KEY.0, KEY.1).unwrap()[0].agent, "claude");
}
