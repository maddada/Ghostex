//! What nobody would see go wrong: a result that is lost or comes twice, a command that outlives
//! its chat, and an agent that gets more out of this than it may do itself.

use rusqlite::Connection;
use serde_json::{json, Value};

use super::endpoint::{self, MOST_PER_CHAT};
use super::message::Ending;
use super::store::{self, Process};
use super::{folder, watch, StopBy, OUTPUT_FILE, RESULT_FILE};
use crate::domain::DomainRepository;
use crate::paths::{get_gxserver_paths, GxserverPaths};
use crate::storage::{initialize_gxserver_storage, open_gxserver_database};

struct Chat {
    _home: tempfile::TempDir,
    paths: GxserverPaths,
    key: (String, String),
}

impl Chat {
    fn new() -> Self {
        Self::with(json!({}))
    }

    fn with(runtime: Value) -> Self {
        let home = tempfile::tempdir().unwrap();
        let paths = get_gxserver_paths(Some(home.path().to_owned()));
        initialize_gxserver_storage(&paths).unwrap();
        let key = {
            let db = open_gxserver_database(&paths).unwrap();
            let repository = DomainRepository::new(&db, "S7k");
            let project = repository
                .create_project(
                    json!({"name":"Waits","path":home.path()})
                        .as_object()
                        .unwrap(),
                )
                .unwrap();
            let project = project["projectId"].as_str().unwrap();
            new_session(&repository, project, runtime)
        };
        Self {
            _home: home,
            paths,
            key,
        }
    }

    fn db(&self) -> crate::storage::GxserverDatabase {
        open_gxserver_database(&self.paths).unwrap()
    }

    fn ask(&self, params: Value) -> Result<Value, String> {
        let db = self.db();
        let repository = DomainRepository::new(&db, "S7k");
        endpoint::handle(
            &self.paths,
            &repository,
            &self.key,
            params.as_object().unwrap(),
        )
        .map(|answer| answer.expect("an operation of kept commands"))
        .map_err(|error| error.message)
    }

    /// A command whose runner is `runner`, as `ghostex wait --wake-me` leaves it.
    fn keep(&self, runner: Process) -> String {
        let kept = self
            .ask(json!({"op":"keep","reason":"Build and tests","seconds":600}))
            .unwrap();
        let id = kept["id"].as_str().unwrap().to_string();
        assert!(store::set_runner(&self.db(), &id, runner).unwrap());
        id
    }

    fn ended(&self, id: &str, ending: &Ending, output: &str) {
        let folder = folder(&self.paths, id);
        std::fs::write(folder.join(OUTPUT_FILE), output).unwrap();
        std::fs::write(
            folder.join(RESULT_FILE),
            serde_json::to_vec(ending).unwrap(),
        )
        .unwrap();
    }

    /// As a gxserver that has just started: it knows only what the database and the folders say.
    fn restart(&self) {
        store::forget_memory(&self.key);
    }

    fn look(&self) {
        watch::look(&self.db(), &self.paths, "S7k", &mut Default::default());
    }

    fn finish_snapshot(&self, before: &store::Kept) -> Option<(String, String)> {
        let db = self.db();
        let repository = DomainRepository::new(&db, "S7k");
        watch::look_at(
            &db,
            &repository,
            &self.paths,
            before,
            &mut Default::default(),
        )
        .unwrap()
    }

    fn messages(&self) -> Vec<(String, bool)> {
        messages(&self.db(), &self.key)
    }

    fn restore(&self) -> (String, String) {
        let db = self.db();
        let repository = DomainRepository::new(&db, "S7k");
        let restored = new_session(&repository, &self.key.0, json!({}));
        crate::session_chat_queue_stranded::move_queue_to_restored(
            &db,
            (&self.key.0, &self.key.1),
            (&restored.0, &restored.1),
        )
        .unwrap();
        restored
    }

    fn lifecycle(&self, state: &str) {
        self.db()
            .execute(
                "UPDATE sessions SET lifecycleState = ?2 WHERE sessionId = ?1",
                [self.key.1.as_str(), state],
            )
            .unwrap();
    }
}

fn new_session(
    repository: &DomainRepository<'_>,
    project: &str,
    runtime: Value,
) -> (String, String) {
    let session = repository
        .create_session(
            json!({
                "projectId": project, "title": "Worker", "kind": "agent", "agentId": "codex",
                "lifecycleState": "running", "runtimeSettings": runtime,
            })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap();
    let id = session["sessionId"].as_str().unwrap().to_string();
    (project.to_string(), id)
}

fn messages(db: &Connection, key: &(String, String)) -> Vec<(String, bool)> {
    let mut statement = db
        .prepare(
            "SELECT text, paused FROM session_chat_queued_prompts \
             WHERE projectId = ?1 AND sessionId = ?2 ORDER BY position",
        )
        .unwrap();
    statement
        .query_map([&key.0, &key.1], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A runner that has ended, as after a reboot.
fn gone() -> Process {
    Process {
        pid: std::process::id(),
        birth: "an earlier boot".to_string(),
    }
}

/// A runner that is there: a process of this test's own, which ends with it.
struct Runner(std::process::Child);

impl Runner {
    fn new() -> Self {
        Self(
            std::process::Command::new("sleep")
                .arg("600")
                .spawn()
                .unwrap(),
        )
    }

    fn process(&self) -> Process {
        Process::of(self.0.id()).unwrap()
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_result_reaches_the_chat_once_also_after_a_restart() {
    let chat = Chat::new();
    let id = chat.keep(gone());
    chat.ended(&id, &Ending::Exited { code: 3 }, "first\nlast line\n");
    chat.restart();
    chat.look();
    chat.look();
    chat.restart();
    chat.look();
    let messages = chat.messages();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].0.contains("ended with exit status 3"));
    assert!(messages[0].0.contains("last line"));
    assert!(!messages[0].1, "it wakes the chat by itself");
}

#[test]
fn a_late_start_is_not_forgotten_by_an_earlier_cleanup() {
    let chat = Chat::new();
    let kept = chat
        .ask(json!({"op":"keep","reason":"Build","seconds":60}))
        .unwrap();
    let id = kept["id"].as_str().unwrap();
    let before = store::of_session(&chat.key.0, &chat.key.1).pop().unwrap();
    assert!(store::set_runner(&chat.db(), id, gone()).unwrap());
    assert!(!store::forget(&chat.db(), &before.id).unwrap());
    chat.ended(id, &Ending::Exited { code: 0 }, "done");
    chat.look();
    assert_eq!(chat.messages().len(), 1);
}

#[test]
fn a_result_waits_for_its_runner_to_exit() {
    let chat = Chat::new();
    let runner = Runner::new();
    let id = chat.keep(runner.process());
    chat.ended(&id, &Ending::Exited { code: 0 }, "done");
    let mut reports = std::collections::HashMap::new();
    watch::look(&chat.db(), &chat.paths, "S7k", &mut reports);
    assert!(chat.messages().is_empty());
    assert!(super::has_any(&chat.key.0, &chat.key.1));
    assert!(reports.contains_key(&id));
    drop(runner);
    watch::look(&chat.db(), &chat.paths, "S7k", &mut reports);
    chat.look();
    assert_eq!(chat.messages().len(), 1);
}

#[test]
fn a_registered_runner_is_stopped_before_it_is_forgotten() {
    let chat = Chat::new();
    let runner = Runner::new();
    let id = chat.keep(runner.process());
    chat.ask(json!({"op":"keepForget", "id":id})).unwrap();
    let kept = store::of_session(&chat.key.0, &chat.key.1).pop().unwrap();
    assert!(matches!(kept.stop, Some((StopBy::Agent, _))));
    drop(runner);
    chat.look();
    assert!(!super::has_any(&chat.key.0, &chat.key.1));
    assert!(chat.messages().is_empty());
}

#[test]
fn a_running_command_waits_and_a_cut_off_one_is_told_once() {
    let chat = Chat::new();
    let runner = Runner::new();
    chat.keep(runner.process());
    chat.restart();
    chat.look();
    assert_eq!(chat.messages(), []);
    assert!(super::has_any(&chat.key.0, &chat.key.1));
    drop(runner);
    chat.restart();
    chat.look();
    chat.look();
    let messages = chat.messages();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].0.contains("was cut off before it was done"));
}

/// Neither half of an ending is ever there without the other.
#[test]
fn a_result_that_cannot_be_queued_now_comes_later() {
    let chat = Chat::new();
    let id = chat.keep(gone());
    chat.ended(&id, &Ending::Exited { code: 0 }, "");
    let db = chat.db();
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON session_chat_queued_prompts
         BEGIN SELECT RAISE(ABORT, 'full'); END;",
    )
    .unwrap();
    chat.look();
    assert!(super::is_kept_id(&chat.key.0, &chat.key.1, &id));
    db.execute_batch("DROP TRIGGER full").unwrap();
    chat.look();
    chat.look();
    assert_eq!(chat.messages().len(), 1);
}

#[test]
fn a_closed_chats_command_is_ended_and_its_message_waits_for_the_chat() {
    let chat = Chat::new();
    let runner = Runner::new();
    let id = chat.keep(runner.process());
    chat.lifecycle("stopped");
    chat.look();
    assert_eq!(
        store::active()
            .iter()
            .find(|kept| kept.id == id)
            .and_then(|kept| kept.stop)
            .map(|(by, _)| by),
        Some(StopBy::Closed)
    );
    drop(runner);
    // The chat comes back as a new session before the command was settled.
    let restored = chat.restore();
    chat.look();
    assert_eq!(chat.messages(), []);
    let messages = messages(&chat.db(), &restored);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].0.contains("because this chat was closed"));
    assert!(messages[0].1, "it waits until the user sends it");
}

#[test]
fn restoring_between_read_and_delivery_keeps_one_paused_result() {
    let chat = Chat::new();
    let id = chat.keep(gone());
    chat.ended(&id, &Ending::Exited { code: 0 }, "done");
    let before = store::of_session(&chat.key.0, &chat.key.1).pop().unwrap();
    chat.lifecycle("stopped");
    let restored = chat.restore();
    assert_eq!(chat.finish_snapshot(&before), Some(restored.clone()));
    assert!(!super::has_any(&restored.0, &restored.1));
    chat.look();
    chat.look();
    assert!(chat.messages().is_empty());
    let delivered = messages(&chat.db(), &restored);
    assert_eq!(delivered.len(), 1);
    assert!(delivered[0].1 && delivered[0].0.contains("done"));
}

#[test]
fn a_move_without_stopping_waits_for_the_result_even_after_stop_hides_the_task() {
    let chat = Chat::new();
    let (project, session) = (&chat.key.0, &chat.key.1);
    let id = chat.keep(gone());
    assert!(store::owes_result(project, session));
    assert_eq!(super::tasks_of(project, session).len(), 1);
    assert!(store::stop(&chat.db(), &id, StopBy::User).unwrap());
    assert_eq!(
        store::stop_all(&chat.db(), project, session, StopBy::User).unwrap(),
        0
    );
    assert!(super::tasks_of(project, session).is_empty());
    assert!(store::owes_result(project, session));
    chat.look();
    assert!(!store::owes_result(project, session));
    assert_eq!(chat.messages().len(), 1);
}

#[test]
fn a_message_for_a_closed_chat_is_paused() {
    let chat = Chat::new();
    let id = chat.keep(gone());
    chat.ended(&id, &Ending::Exited { code: 0 }, "done");
    chat.lifecycle("stopped");
    chat.look();
    let messages = chat.messages();
    assert!(messages.len() == 1 && messages[0].1, "{messages:?}");
}

#[test]
fn an_agent_that_cancels_gets_no_message_and_cannot_cancel_anothers() {
    let chat = Chat::new();
    let id = chat.keep(gone());
    let other = Chat::new();
    other
        .ask(json!({"op":"keepCancel","id":id}))
        .expect_err("another chat's command");
    let before = store::of_session(&chat.key.0, &chat.key.1).pop().unwrap();
    chat.ask(json!({"op":"keepCancel","id":id})).unwrap();
    assert!(!store::owes_result(&chat.key.0, &chat.key.1));
    assert_eq!(chat.finish_snapshot(&before), None);
    assert!(!super::has_any(&chat.key.0, &chat.key.1));
    chat.look();
    assert_eq!(chat.messages(), []);
    assert!(!super::has_any(&chat.key.0, &chat.key.1));
}

#[test]
fn a_gone_chat_leaves_nothing_running_or_waiting() {
    let chat = Chat::new();
    let id = chat.keep(gone());
    chat.db()
        .execute("DELETE FROM sessions WHERE sessionId = ?1", [&chat.key.1])
        .unwrap();
    chat.look();
    assert!(!super::is_kept_id(&chat.key.0, &chat.key.1, &id));
    assert_eq!(chat.messages(), []);
}

#[test]
fn git_global_options_precede_the_command() {
    let git = |action: &str| {
        [
            "/usr/bin/git",
            "-C",
            "test folder",
            "-c",
            "color.ui=false",
            action,
            "-f",
        ]
        .map(str::to_owned)
    };
    assert!(super::deletes(&git("clean")));
    assert!(!super::deletes(&git("fetch")));
}

#[test]
fn what_may_not_leave_a_command_running_is_refused() {
    let request = json!({"op":"keep","reason":"Build","seconds":60});
    let read_only = Chat::with(json!({ (crate::coordinators::READ_ONLY_THREAD_KEY): true }));
    read_only.ask(request.clone()).expect_err("read-only");
    let sleeping = Chat::new();
    sleeping.lifecycle("sleeping");
    sleeping.ask(request.clone()).expect_err("not running");
    let chat = Chat::new();
    chat.ask(json!({"op":"keep","reason":"Build","seconds":9 * 3600}))
        .expect_err("too long");
    for _ in 0..MOST_PER_CHAT {
        chat.ask(request.clone()).unwrap();
    }
    chat.ask(request).expect_err("too many");
}

/// Only a runner of this very command is ever signalled for it, whatever pid the caller names.
#[test]
fn another_process_is_no_runner() {
    let chat = Chat::new();
    let id = chat
        .ask(json!({"op":"keep","reason":"Build","seconds":60}))
        .unwrap()["id"]
        .clone();
    chat.ask(json!({"op":"keepStarted","id":id,"runner":std::process::id()}))
        .expect_err("not a runner");
    assert!(!super::is_kept_id(
        &chat.key.0,
        &chat.key.1,
        id.as_str().unwrap()
    ));
    assert!(!folder(&chat.paths, id.as_str().unwrap()).exists());
}

#[test]
fn the_chat_lists_a_kept_command_beside_the_agents_own() {
    let chat = Chat::new();
    let runner = Runner::new();
    let id = chat.keep(runner.process());
    let mut frame = json!({"terminalActivity": {
        "kind": "shells-running", "label": "1 shell", "detectedAt": "2027-01-01T00:00:00.000Z",
        "background": {"count": 1, "stoppable": true, "tasks": [{"id": "b1", "kind": "shell"}]},
    }});
    super::insert_into_frame(frame.as_object_mut().unwrap(), &chat.key.0, &chat.key.1);
    let background = &frame["terminalActivity"]["background"];
    assert_eq!(background["count"], 2);
    assert_eq!(background["tasks"][0]["id"], id.as_str());
    assert_eq!(background["tasks"][1]["id"], "b1");
    assert_eq!(background["tasks"][0]["stoppable"], true);
    let mut busy = json!({"terminalActivity":{"kind":"working"}});
    super::insert_into_frame(busy.as_object_mut().unwrap(), &chat.key.0, &chat.key.1);
    assert_eq!(busy["terminalActivity"]["kind"], "working");
    assert_eq!(
        busy["terminalActivity"]["background"]["tasks"][0]["id"],
        id.as_str()
    );
    let mut idle = json!({});
    super::insert_into_frame(idle.as_object_mut().unwrap(), &chat.key.0, &chat.key.1);
    assert_eq!(idle["terminalActivity"]["background"]["count"], 1);
}
