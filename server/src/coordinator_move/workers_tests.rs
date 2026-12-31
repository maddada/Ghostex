use super::*;
use crate::coordinators::{link_remote_thread, link_thread};

struct Computer {
    db: Connection,
    project: String,
    _folder: tempfile::TempDir,
}

fn computer(server_id: &str) -> Computer {
    let folder = tempfile::tempdir().expect("folder");
    let mut db = Connection::open_in_memory().expect("db");
    crate::storage::run_gxserver_migrations(&mut db).expect("migrations");
    let made = DomainRepository::new(&db, server_id)
        .create_project(
            json!({ "name": "Shop", "path": folder.path().to_string_lossy() })
                .as_object()
                .expect("params"),
        )
        .expect("project");
    Computer {
        db,
        project: made["projectId"].as_str().expect("id").to_string(),
        _folder: folder,
    }
}

fn worker(on: &Computer, server_id: &str) -> Key {
    let made = DomainRepository::new(&on.db, server_id)
        .create_session(
            json!({ "projectId": on.project, "title": "Worker", "agentId": "claude" })
                .as_object()
                .expect("params"),
            false,
        )
        .expect("session");
    (
        on.project.clone(),
        made["sessionId"].as_str().expect("id").to_string(),
    )
}

fn coordinator_of(on: &Computer, server_id: &str, worker: &Key) -> Option<String> {
    let session = DomainRepository::new(&on.db, server_id)
        .get_session(&worker.0, &worker.1)
        .expect("read")
        .expect("there");
    crate::coordinators::remote_coordinator_of_session(&session)
}

fn says(words: &str) -> Shown {
    Shown {
        title: "Worker".into(),
        reply: Some((Some("m7".into()), words.into())),
        activity_ms: Some(70),
    }
}

fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count")
}

#[test]
fn workers_stay_and_report_to_the_coordinator_there() {
    let (old, new) = (computer("S1a"), computer("S2b"));
    let chief: Key = (old.project.clone(), "G1".into());
    let (quiet, busy) = (worker(&old, "S1a"), worker(&old, "S1a"));
    let theirs = worker(&new, "S2b");
    for its in [&quiet, &busy] {
        link_thread(&old.db, &its.0, &its.1, &chief.0, &chief.1, "Fix the door").expect("linked");
    }
    old.db
        .execute(
            "UPDATE coordinator_threads SET reportedAt = 'then', lastReport = 'The door  is in', \
             observedWorking = (sessionId = ?1)",
            [&busy.1],
        )
        .expect("reported");
    for (server, session) in [("S2b", &theirs), ("S3c", &("P3".into(), "G3".into()))] {
        link_remote_thread(
            &old.db,
            &(server.to_string(), session.0.clone(), session.1.clone()),
            &chief,
            "Paint",
            "Painter",
        )
        .expect("linked");
    }
    let waits = crate::coordinators::WordKind::Waiting;
    crate::coordinators::note_word(&old.db, &quiet, waits, "the paint", None, 0).expect("said");
    let waits_for = |db: &Connection, its: &Key| {
        crate::coordinators::standing_wait(db, its, 1).map(|wait| wait.reason)
    };
    let shown = [&quiet, &busy]
        .into_iter()
        .map(|its| (its.clone(), says("The door is in")));
    let workers = read(&old.db, "S1a", &chief, &shown.collect()).expect("read");
    assert_eq!(workers.len(), 4);

    let there: Key = (new.project.clone(), "G9".into());
    let linked = link_here(&new.db, "S2b", &there, &workers).expect("linked");
    assert_eq!(linked, 4);
    assert_eq!(count(&new.db, "coordinator_threads"), 1);
    assert_eq!(count(&new.db, "coordinator_remote_threads"), 3);
    // The reply of the quiet one was reported already, the turn of the busy one has to be.
    let kept = |its: &Key| {
        crate::coordinators::read_remote_thread(
            &new.db,
            &("S1a".to_string(), its.0.clone(), its.1.clone()),
        )
        .expect("read")
        .expect("there")
    };
    assert_eq!(kept(&quiet).reported_message_id.as_deref(), Some("m7"));
    assert_eq!(kept(&quiet).checked_activity_ms, Some(70));
    assert!(kept(&busy).observed_working);
    assert_eq!(kept(&busy).reported_message_id, None);
    let its_name = ("S1a".to_string(), quiet.0.clone(), quiet.1.clone());
    let its_name = crate::coordinators::remote_words_key(&its_name);
    assert_eq!(waits_for(&new.db, &its_name).as_deref(), Some("the paint"));
    // Once more, as after a lost answer.
    assert_eq!(
        link_here(&new.db, "S2b", &there, &workers).expect("again"),
        4
    );

    let to = Place {
        server_id: "S2b".into(),
        project_id: there.0.clone(),
        session_id: there.1.clone(),
        computer: "Server".into(),
    };
    let_go(&old.db, "S1a", &chief, &to).expect("let go");
    assert_eq!(count(&old.db, "coordinator_threads"), 0);
    assert_eq!(count(&old.db, "coordinator_remote_threads"), 0);
    let named = format!("S2b:{}:G9", there.0);
    assert_eq!(coordinator_of(&old, "S1a", &quiet), Some(named.clone()));

    // And home again: the marks are gone, the links are its own.
    let back = read(&new.db, "S2b", &there, &HashMap::new()).expect("read");
    let home: Key = (old.project.clone(), "G2".into());
    assert_eq!(link_here(&old.db, "S1a", &home, &back).expect("linked"), 4);
    assert_eq!(count(&old.db, "coordinator_threads"), 2);
    assert_eq!(waits_for(&old.db, &quiet).as_deref(), Some("the paint"));
    assert_eq!(coordinator_of(&old, "S1a", &quiet), None);
}

#[test]
fn a_worker_on_a_third_computer_follows_only_from_its_own_coordinator() {
    let third = computer("S3c");
    let its = worker(&third, "S3c");
    let repository = DomainRepository::new(&third.db, "S3c");
    name_coordinator(&repository, &its, Some("S1a:P1:G1")).expect("named");
    let told = |from: &str, to: &str| follow(&third.db, "S3c", &its, from, to).expect("told");
    assert!(!told("S1a:P1:G2", "S2b:P9:G9"));
    assert!(told("S1a:P1:G1", "S2b:P9:G9"));
    assert!(!told("S1a:P1:G1", "S2b:P9:G9"));
    assert_eq!(
        coordinator_of(&third, "S3c", &its).as_deref(),
        Some("S2b:P9:G9")
    );
}

#[test]
fn a_turn_that_ended_while_nobody_looked_is_reported_there() {
    let old = computer("S1a");
    let chief: Key = (old.project.clone(), "G1".into());
    let its = worker(&old, "S1a");
    link_thread(&old.db, &its.0, &its.1, &chief.0, &chief.1, "Fix it").expect("linked");
    let packed = |words: &str| {
        let shown = HashMap::from([(its.clone(), says(words))]);
        read(&old.db, "S1a", &chief, &shown)
            .expect("read")
            .remove(0)
    };
    // Never reported: the first reply is news there without any mark.
    assert_eq!(packed("Done").reported_message_id, None);
    assert!(!packed("Done").observed_working);
    old.db
        .execute(
            "UPDATE coordinator_threads SET reportedAt = 'then', lastReport = 'Done'",
            [],
        )
        .expect("reported");
    assert_eq!(packed("Done").reported_message_id.as_deref(), Some("m7"));
    assert!(packed("Done, and the window too").observed_working);
}

/// A worker stays behind and ends after its coordinator moved: the user hears once, from the new
/// computer, that all is done.
#[test]
fn all_done_is_still_said_after_a_move() {
    use crate::coordinator_move::records::Records;
    use crate::session_status::compute_activity_update;
    let (old, new) = (computer("S1a"), computer("S2b"));
    let (chief, its) = (worker(&old, "S1a"), worker(&old, "S1a"));
    crate::coordinators::insert_coordinator(&old.db, &chief.0, &chief.1, "Ship it", "")
        .expect("coordinator");
    link_thread(&old.db, &its.0, &its.1, &chief.0, &chief.1, "Fix the door").expect("linked");
    crate::coordinators::set_thread_observed_working(&old.db, &its.0, &its.1).expect("works");

    let there = worker(&new, "S2b");
    crate::coordinators::insert_coordinator(&new.db, &there.0, &there.1, "", "").expect("opened");
    let records = Records::read(&old.db, &chief).expect("read");
    let workers = read(&old.db, "S1a", &chief, &HashMap::new()).expect("workers");
    records.write(&new.db, &there).expect("written");
    link_here(&new.db, "S2b", &there, &workers).expect("linked");

    let says_finished = || {
        let at = now_iso();
        let transcript = new._folder.path().join("chat.jsonl");
        let rows = [
            json!({ "type": "user", "uuid": "u1", "timestamp": at, "message": { "role": "user",
                "content": "<ghostex-system>\nA thread finished.\n</ghostex-system>" } }),
            json!({ "type": "assistant", "uuid": "a1", "timestamp": at, "message": { "id": "m1",
                "role": "assistant", "stop_reason": "end_turn",
                "content": [{ "type": "text", "text": "The door is in." }] } }),
        ];
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        std::fs::write(&transcript, text).expect("transcript");
        let session = json!({
            "projectId": there.0, "sessionId": there.1, "agentId": "claude",
            "lifecycleState": "running",
            "runtimeSettings": { "agentName": "claude", "agentSessionPath": transcript,
                "agentActivity": { "activity": "working", "workingStartedAt": at } },
        });
        let ends = json!({ "activity": "attention", "attentionSource": "turnComplete",
            "agentName": "claude" });
        let mut update = compute_activity_update(&session, ends.as_object().expect("params"), None);
        assert!(update.entered_attention);
        let repository = DomainRepository::new(&new.db, "S2b");
        !crate::coordinators::quiet_turn_end(&repository, &session, &mut update)
    };
    // No turn of the coordinator ends there while the worker still works.
    let seen = ("S1a".to_string(), its.0.clone(), its.1.clone());
    crate::coordinators::record_remote_thread_progress(&new.db, &seen, false, "finished")
        .expect("seen");
    assert!(says_finished(), "all done");
    assert!(!says_finished(), "once");
}
