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

fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .expect("count")
}

#[test]
fn workers_stay_and_report_to_the_coordinator_there() {
    let (old, new) = (computer("S1old"), computer("S2new"));
    let chief: Key = (old.project.clone(), "G1".into());
    let (quiet, busy) = (worker(&old, "S1old"), worker(&old, "S1old"));
    let theirs = worker(&new, "S2new");
    for its in [&quiet, &busy] {
        link_thread(&old.db, its, &chief, "Fix the door").expect("linked");
    }
    old.db
        .execute(
            "UPDATE coordinator_threads SET reportedAt = 'then', observedWorking = (sessionId = ?1)",
            [&busy.1],
        )
        .expect("reported");
    for (server, session) in [("S2new", &theirs), ("S3far", &("P3".into(), "G3".into()))] {
        link_remote_thread(
            &old.db,
            &(server.to_string(), session.0.clone(), session.1.clone()),
            &chief,
            "Paint",
            "Painter",
        )
        .expect("linked");
    }
    let shown = [&quiet, &busy].into_iter().map(|its| {
        let shown = Shown {
            title: "Worker".into(),
            reply_id: Some("m7".into()),
            activity_ms: Some(70),
        };
        (its.clone(), shown)
    });
    let workers = read(&old.db, "S1old", &chief, &shown.collect()).expect("read");
    assert_eq!(workers.len(), 4);

    let there: Key = (new.project.clone(), "G9".into());
    let linked = link_here(&new.db, "S2new", &there, &workers).expect("linked");
    assert_eq!(linked, 4);
    assert_eq!(count(&new.db, "coordinator_threads"), 1);
    assert_eq!(count(&new.db, "coordinator_remote_threads"), 3);
    // The reply of the quiet one was reported already, the turn of the busy one has to be.
    let kept = |its: &Key| {
        crate::coordinators::read_remote_thread(
            &new.db,
            &("S1old".to_string(), its.0.clone(), its.1.clone()),
        )
        .expect("read")
        .expect("there")
    };
    assert_eq!(kept(&quiet).reported_message_id.as_deref(), Some("m7"));
    assert_eq!(kept(&quiet).checked_activity_ms, Some(70));
    assert!(kept(&busy).observed_working);
    assert_eq!(kept(&busy).reported_message_id, None);
    // Once more, as after a lost answer.
    assert_eq!(
        link_here(&new.db, "S2new", &there, &workers).expect("again"),
        4
    );

    let to = Place {
        server_id: "S2new".into(),
        project_id: there.0.clone(),
        session_id: there.1.clone(),
        computer: "Server".into(),
    };
    let_go(&old.db, "S1old", &chief, &to).expect("let go");
    assert_eq!(count(&old.db, "coordinator_threads"), 0);
    assert_eq!(count(&old.db, "coordinator_remote_threads"), 0);
    let named = format!("S2new:{}:G9", there.0);
    assert_eq!(coordinator_of(&old, "S1old", &quiet), Some(named.clone()));

    // And home again: the marks are gone, the links are its own.
    let back = read(&new.db, "S2new", &there, &HashMap::new()).expect("read");
    link_here(&old.db, "S1old", &chief, &back).expect("linked");
    assert_eq!(count(&old.db, "coordinator_threads"), 2);
    assert_eq!(coordinator_of(&old, "S1old", &quiet), None);
}

#[test]
fn a_worker_on_a_third_computer_follows_only_from_its_own_coordinator() {
    let third = computer("S3far");
    let its = worker(&third, "S3far");
    let repository = DomainRepository::new(&third.db, "S3far");
    name_coordinator(&repository, &its, Some("S1old:P1:G1")).expect("named");
    let told = |from: &str, to: &str| follow(&third.db, "S3far", &its, from, to).expect("told");
    assert!(!told("S1old:P1:G2", "S2new:P9:G9"));
    assert!(told("S1old:P1:G1", "S2new:P9:G9"));
    assert!(!told("S1old:P1:G1", "S2new:P9:G9"));
    assert_eq!(
        coordinator_of(&third, "S3far", &its).as_deref(),
        Some("S2new:P9:G9")
    );
}
