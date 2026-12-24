//! Folding the sessions opened before Ghostex recorded who opened them (subworker_links/backfill.rs).

use serde_json::json;

use super::*;
use crate::agents::subworker_links::{
    add_subworker_link, backfill_subworker_links, read_subworker_link, remove_subworker_link,
};
use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;

const SERVER: &str = "S1u";

struct Fixture<'a> {
    db: &'a rusqlite::Connection,
    repository: DomainRepository<'a>,
    project: String,
}

impl Fixture<'_> {
    fn session(&self, title: &str, first_message: Option<&str>) -> SessionKey {
        let mut settings = json!({ "agentName": "claude" });
        if let Some(message) = first_message {
            settings["firstUserMessage"] = json!(message);
        }
        let session = self
            .repository
            .create_session(
                json!({
                    "agentId": "claude",
                    "kind": "agent",
                    "projectId": self.project,
                    "runtimeSettings": settings,
                    "title": title,
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap();
        let key = (
            self.project.clone(),
            session["sessionId"].as_str().unwrap().to_string(),
        );
        self.set(&key, "lifecycleState = 'sleeping'");
        key
    }

    fn set(&self, key: &SessionKey, change: &str) {
        self.db
            .execute(
                &format!("UPDATE sessions SET {change} WHERE projectId = ?1 AND sessionId = ?2"),
                [&key.0, &key.1],
            )
            .unwrap();
    }

    fn make_coordinator(&self, key: &SessionKey) {
        self.db
            .execute(
                "INSERT INTO coordinators (projectId, sessionId, goal, instructions, memoryJson, createdAt, updatedAt) VALUES (?1, ?2, '', '', '{}', '', '')",
                [&key.0, &key.1],
            )
            .unwrap();
    }

    fn make_thread(&self, key: &SessionKey, coordinator: &SessionKey) {
        self.db
            .execute(
                "INSERT INTO coordinator_threads (projectId, sessionId, coordinatorProjectId, coordinatorSessionId, task, createdAt, updatedAt) VALUES (?1, ?2, ?3, ?4, '', '', '')",
                [&key.0, &key.1, &coordinator.0, &coordinator.1],
            )
            .unwrap();
    }

    fn backfill(&self) {
        backfill_subworker_links(self.db, &self.repository);
    }

    fn opener(&self, key: &SessionKey) -> Option<SessionKey> {
        read_subworker_link(self.db, "", &key.0, &key.1).map(|link| link.opener_key())
    }
}

fn with_fixture(test: impl FnOnce(&Fixture<'_>)) {
    let (temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, SERVER);
    let project = repository
        .create_project(
            json!({ "name": "Shop", "path": temp.path().to_string_lossy() })
                .as_object()
                .unwrap(),
        )
        .unwrap();
    let project = project["projectId"].as_str().unwrap().to_string();
    test(&Fixture {
        db: &db,
        repository,
        project,
    });
}

/// An agent's message as its sender writes it.
fn message(from: &SessionKey) -> String {
    format!(
        "Review the diff.\n\nMessage from another agent\nAgent: Claude\nSession: Fix the checkout\nSession ID: {}\nAgent ID: claude\nAgent Session ID: a-1\nReply to: {SERVER}:{}:{}",
        from.1, from.0, from.1
    )
}

/// The same message as most sessions store it.
fn one_line(from: &SessionKey) -> String {
    message(from)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn a_first_message_folds_its_session_however_its_lines_were_stored_and_never_lets_it_close() {
    with_fixture(|fixture| {
        let worker = fixture.session("Worker", None);
        let pasted = format!(
            "<pasted_content id=\"b1\">\n{}\n</pasted_content id=\"b1\">",
            message(&worker)
        );
        let command = crate::coordinators::place_agent_message_block(
            message(&worker).split_once("\n\n").unwrap().1,
            "/review the diff",
        );
        let command_one_line = command.split_whitespace().collect::<Vec<_>>().join(" ");
        let subworkers: Vec<SessionKey> = [
            message(&worker),
            one_line(&worker),
            pasted,
            command,
            command_one_line,
        ]
        .iter()
        .map(|text| fixture.session("Review", Some(text)))
        .collect();
        fixture.backfill();
        for subworker in &subworkers {
            let link = read_subworker_link(fixture.db, "", &subworker.0, &subworker.1).unwrap();
            assert_eq!(link.opener_key(), worker);
            // The watcher closes only a link without this (server/subworker_runtime.rs).
            assert!(link.closed_at.is_some());
            let session = fixture
                .repository
                .get_session(&subworker.0, &subworker.1)
                .unwrap()
                .unwrap();
            assert_eq!(session["lifecycleState"], "sleeping");
        }
    });
}

#[test]
fn chats_of_the_user_coordinators_and_threads_stay_where_they_are() {
    with_fixture(|fixture| {
        let worker = fixture.session("Worker", None);
        let coordinator = fixture.session("Coordinator", None);
        fixture.make_coordinator(&coordinator);
        let text = one_line(&worker);

        let plain = fixture.session("Mine", Some("Fix the login page"));
        let quoted = fixture.session("Asked about it", Some(&format!("{text} What is this?")));
        let passed_on = fixture.session(
            "Passed on",
            Some(&format!(
                "What is this? <pasted_content id=\"b1\"> {text} </pasted_content id=\"b1\">"
            )),
        );
        let thread = fixture.session("Thread", Some(&text));
        fixture.make_thread(&thread, &coordinator);
        let second_coordinator = fixture.session("Second coordinator", Some(&text));
        fixture.make_coordinator(&second_coordinator);
        let from_coordinator = fixture.session("Asked for", Some(&one_line(&coordinator)));
        let mut unchanged = vec![
            plain,
            quoted,
            passed_on,
            thread,
            second_coordinator,
            from_coordinator,
            worker.clone(),
            coordinator,
        ];
        let opened_by_user = fixture.session("Opened by the user", Some(&text));
        fixture.set(
            &opened_by_user,
            "runtimeSettingsJson = json_set(runtimeSettingsJson, '$.userNewSession', json('true'))",
        );
        unchanged.push(opened_by_user);
        for column in ["isPinned", "isFavorite", "isParked"] {
            let kept = fixture.session(column, Some(&text));
            fixture.set(&kept, &format!("{column} = 1"));
            unchanged.push(kept);
        }
        fixture.backfill();
        for key in &unchanged {
            assert_eq!(fixture.opener(key), None);
        }
    });
}

#[test]
fn a_closed_workers_subworker_folds_under_its_coordinator_or_stays() {
    with_fixture(|fixture| {
        let coordinator = fixture.session("Coordinator", None);
        fixture.make_coordinator(&coordinator);
        let worker = fixture.session("Worker", None);
        fixture.make_thread(&worker, &coordinator);
        let alone = fixture.session("Worker of nobody", None);
        for closed in [&worker, &alone] {
            fixture.set(closed, "lifecycleState = 'stopped'");
        }
        let subworker = fixture.session("Review", Some(&one_line(&worker)));
        let orphan = fixture.session("Review", Some(&one_line(&alone)));
        fixture.backfill();
        assert_eq!(fixture.opener(&subworker), Some(coordinator));
        assert_eq!(fixture.opener(&orphan), None);
    });
}

#[test]
fn a_computer_that_ran_the_first_pass_gets_what_it_missed_once() {
    with_fixture(|fixture| {
        let worker = fixture.session("Worker", None);
        let text = one_line(&worker);
        let missed = fixture.session("Missed", Some(&text));
        let recorded = fixture.session("Recorded", Some(&text));
        add_subworker_link(fixture.db, "", &recorded, &worker, "Recorded").unwrap();
        let standalone = fixture.session("Standalone", Some(&text));
        fixture.set(&missed, "createdAt = '2026-06-18T00:00:00.000Z'");
        fixture.set(&standalone, "createdAt = '2026-06-20T00:00:00.000Z'");
        // Written with the time 2026-06-19.
        write_metadata_value(fixture.db, "subworkerLinks.backfilled", json!(1));
        fixture.backfill();
        assert_eq!(fixture.opener(&missed), Some(worker));
        assert_eq!(fixture.opener(&standalone), None);
        // A subworker recorded when it was opened keeps closing by itself.
        let link = read_subworker_link(fixture.db, "", &recorded.0, &recorded.1).unwrap();
        assert_eq!(link.closed_at, None);

        let later = fixture.session("Later", Some(&text));
        fixture.set(&later, "createdAt = '2026-06-18T00:00:00.000Z'");
        fixture.backfill();
        assert_eq!(fixture.opener(&later), None);
    });
}

#[test]
fn a_subworker_taken_out_stays_out() {
    with_fixture(|fixture| {
        let worker = fixture.session("Worker", None);
        let chat = fixture.session("Mine after all", Some(&one_line(&worker)));
        fixture.backfill();
        assert_eq!(fixture.opener(&chat), Some(worker));
        // Keep as a Normal Session (agents/lead_links, op `unlink`).
        remove_subworker_link(fixture.db, "", &chat.0, &chat.1).unwrap();
        fixture.backfill();
        assert_eq!(fixture.opener(&chat), None);
    });
}
