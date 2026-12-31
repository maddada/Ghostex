//! A coordinator goes from one computer to another and back, with the connection cut after each
//! step. There is always exactly one of it that may start, and nothing it keeps is missing.
//! No agent runs here: what starts and stops one is around these steps, not in them.

use std::collections::HashMap;
use std::sync::Arc;

use super::*;
use crate::acp::AcpApprovalLevel;
use crate::coordinators::{
    self, handle_coordinator_endpoint, insert_coordinator, link_thread, Allowed,
};
use crate::domain::DomainRepository;
use crate::joined_chat::record::JoinedChat;
use crate::joined_chat::{computer, dividers, history, switch};
use crate::server::AppState;
use crate::storage::GxserverDatabase;
use ledger::{Place, State};
use parcel::Parcel;
use serde_json::{json, Map, Value};

struct Computer {
    state: Arc<AppState>,
    project: String,
    _folder: tempfile::TempDir,
}

fn params(value: Value) -> Map<String, Value> {
    value.as_object().expect("params").clone()
}

impl Computer {
    fn new(server_id: &str) -> Self {
        let folder = tempfile::tempdir().expect("folder");
        let paths = crate::paths::get_gxserver_paths(Some(folder.path().to_path_buf()));
        let state = crate::server::tests::helpers::test_app_state_for(paths, server_id);
        let db = switch::open(&state).expect("db");
        let project = DomainRepository::new(&db, server_id)
            .create_project(&params(json!({ "name": "Shop", "path": folder.path() })))
            .expect("project");
        let project = project["projectId"].as_str().expect("id").to_string();
        Self {
            state,
            project,
            _folder: folder,
        }
    }

    fn id(&self) -> &str {
        &self.state.metadata.server_id
    }

    fn db(&self) -> GxserverDatabase {
        switch::open(&self.state).expect("db")
    }

    fn chat(&self, title: &str, runtime: Value) -> Key {
        let session = DomainRepository::new(&self.db(), self.id())
            .create_session(
                &params(json!({
                    "projectId": self.project, "kind": "agent", "agentId": "claude",
                    "title": title, "runtimeSettings": runtime,
                })),
                false,
            )
            .expect("session");
        let id = session["sessionId"].as_str().expect("id").to_string();
        (self.project.clone(), id)
    }

    fn work(&self, key: &Key, mut request: Value) -> Value {
        request["projectId"] = json!(key.0);
        request["sessionId"] = json!(key.1);
        let db = self.db();
        let repository = DomainRepository::new(&db, self.id());
        handle_coordinator_endpoint("/api/coordinatorWork", &db, &repository, &params(request))
            .expect("work")
            .result
    }

    /// A coordinator that said something, with an item, a message in its queue and one worker.
    fn with_coordinator(&self) -> Key {
        let key = self.chat("Shop lead", json!({ "agentName": "claude" }));
        let folder = history::folder(&self.state.paths.app_data_dir, &key.0, &key.1);
        let said = dividers::moved("yesterday", "today", false, 1_000);
        let written = history::append(&folder, None, &[said]).expect("history");
        let joined = JoinedChat {
            history: written.path.to_string_lossy().into_owned(),
            history_bytes: written.bytes,
            turns: 1,
            last_agent_id: "claude".into(),
            ..JoinedChat::default()
        };
        let mut runtime = params(json!({ "agentName": "claude" }));
        joined.write_to(&mut runtime);
        let db = self.db();
        DomainRepository::new(&db, self.id())
            .update_session(&params(json!({
                "projectId": key.0, "sessionId": key.1, "runtimeSettings": runtime,
            })))
            .expect("runtime");
        insert_coordinator(&db, &key.0, &key.1, "Open the shop", "Be kind").expect("coordinator");
        self.work(&key, json!({ "op": "add", "title": "Paint the door" }));
        self.queue(&key, "What about the door?");
        let worker = self.chat("Painter", json!({ "agentName": "claude" }));
        link_thread(&db, &worker.0, &worker.1, &key.0, &key.1, "Paint the door").expect("worker");
        key
    }

    fn queue(&self, key: &Key, text: &str) {
        let db = self.db();
        crate::session_chat_queue::append_prompt(
            None,
            &db,
            &key.0,
            &key.1,
            text,
            false,
            &[],
            None,
            None,
        )
        .expect("queued");
    }

    fn queued(&self, key: &Key) -> Vec<String> {
        let queue = crate::session_chat_queue::read_snapshot(&self.db(), &key.0, &key.1);
        let queue = queue.expect("queue").queue;
        queue.into_iter().map(|prompt| prompt.text).collect()
    }

    /// Step 1, as far as the database is concerned.
    fn pack(&self, key: &Key, to: &Self) -> Parcel {
        let db = self.db();
        let found = durable::write(&db, |step| {
            ledger::pack(step, self.id(), key, to.id(), now_ms(), now_ms() + 60_000)
        })
        .expect("packed");
        let names = (self.id().to_string(), to.id().to_string());
        leaving::wrap_with(&self.state, &db, &found, names, &HashMap::new()).expect("wrapped")
    }

    fn receive(&self, parcel: &Parcel) -> Result<Value> {
        arriving::receive(&self.state, json!(parcel), &self.project, None, Vec::new())
    }

    fn let_go(&self, parcel: &Parcel, to: &Place) -> Result<String> {
        let (db, id) = (self.db(), &parcel.move_id);
        leaving::let_go(&self.state, &db, id, to, &parcel.seal, |_| true)
    }

    fn open(&self, parcel: &Parcel, secret: &str) -> Result<ledger::Move> {
        arriving::open_here(&self.state, &parcel.move_id, Some(secret)).map(|(row, _)| row)
    }

    fn close(&self, parcel: &Parcel, there: &Place, mail: &[String]) -> Result<()> {
        let (db, id) = (self.db(), &parcel.move_id);
        let left = leaving::leave(&self.state, &db, id, there, &parcel.counts, mail)?;
        left.map_or(Ok(()), |row| leaving::closed(&self.state, &db, &row))
    }

    fn may_start(&self, key: &Key) -> bool {
        start_refusal(&self.db(), key).expect("read").is_none()
    }

    fn has(&self, key: &Key) -> bool {
        let db = self.db();
        coordinators::read_coordinator(&db, &key.0, &key.1)
            .expect("read")
            .is_some()
    }
}

fn place(answer: &Value) -> Place {
    Place {
        computer: "The new one".into(),
        ..Place::of(answer)
    }
}

fn key(place: &Place) -> Key {
    (place.project_id.clone(), place.session_id.clone())
}

#[test]
fn everything_goes_along_and_only_one_may_start_after_each_step() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();

    let parcel = old.pack(&here, &new);
    assert!(!old.may_start(&here), "packed, it waits");
    let there = place(&new.receive(&parcel).expect("received"));
    // Cut off, and asked again: the same chat.
    assert_eq!(place(&new.receive(&parcel).expect("again")), there);
    assert!(!new.has(&key(&there)), "nothing shows there yet");
    assert!(!new.may_start(&key(&there)));

    assert!(new.open(&parcel, "not the key").is_err());
    let secret = old.let_go(&parcel, &there).expect("the key");
    assert_eq!(old.let_go(&parcel, &there).expect("again"), secret);
    assert!(!old.may_start(&here));

    new.open(&parcel, &secret).expect("open");
    new.open(&parcel, &secret).expect("open twice");
    assert!(new.may_start(&key(&there)) && !old.may_start(&here));

    old.close(&parcel, &there, &[]).expect("closed");
    old.close(&parcel, &there, &[]).expect("closed twice");
    assert!(!old.may_start(&here));
    assert_eq!(new.queued(&key(&there)), ["What about the door?"]);
    assert!(old.queued(&here).is_empty());
    let items = new.work(&key(&there), json!({ "op": "list" }));
    assert_eq!(items["items"][0]["title"], "Paint the door");
    let led = coordinators::list_remote_threads(&new.db()).expect("workers");
    assert_eq!(led.len(), 1);
    assert_eq!(led[0].server_id, "S1a");
    assert!(coordinators::list_open_threads(&old.db())
        .expect("workers")
        .is_empty());
}

#[test]
fn it_goes_back_and_the_later_copy_is_known() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    old.close(&parcel, &there, &[]).expect("closed");

    let parcel = new.pack(&key(&there), &old);
    let back = place(&old.receive(&parcel).expect("received"));
    let secret = new.let_go(&parcel, &back).expect("the key");
    old.open(&parcel, &secret).expect("open");
    new.close(&parcel, &back, &[]).expect("closed");
    assert!(old.may_start(&key(&back)));
    assert!(!old.may_start(&here) && !new.may_start(&key(&there)));
    // Its worker is this computer's own again.
    let led = coordinators::list_open_threads(&old.db()).expect("workers");
    assert_eq!(led.len(), 1);
    assert_eq!(led[0].coordinator_key(), key(&back));
}

#[test]
fn a_message_that_comes_on_the_way_follows_once() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    old.queue(&here, "The door is dry");
    let there = place(&new.receive(&parcel).expect("received"));
    // It doesn't hold the move up.
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");

    let error = old.close(&parcel, &there, &[]).expect_err("it waits");
    assert_eq!(error.code, leaving::MAIL_WAITS_CODE);
    let mail = leaving::mail(&old.state, &old.db(), &parcel.move_id).expect("mail");
    let message = &mail["messages"][0];
    assert_eq!(message["text"], "The door is dry");
    for _ in 0..2 {
        arriving::deliver(&new.state, &new.db(), &parcel.move_id, message).expect("delivered");
    }
    let id = message["id"].as_str().expect("id").to_string();
    old.close(&parcel, &there, &[id]).expect("closed");
    assert_eq!(
        new.queued(&key(&there)),
        ["What about the door?", "The door is dry"]
    );
}

#[test]
fn a_paused_message_waits_there_too() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let pause = |text: &str| {
        let db = old.db();
        let queue = crate::session_chat_queue::read_snapshot(&db, &here.0, &here.1);
        let queue = queue.expect("queue").queue;
        let prompt = queue.iter().find(|prompt| prompt.text == text);
        let id = &prompt.expect("in the queue").id;
        crate::session_chat_queue::set_prompt_paused(&db, &here.0, &here.1, id, true)
            .expect("paused");
    };
    old.queue(&here, "Not yet: sell it");
    let stale = old.pack(&here, &new);
    let there = place(&new.receive(&stale).expect("received"));
    pause("Not yet: sell it");
    assert!(
        old.let_go(&stale, &there).is_err(),
        "it was packed as one to send"
    );
    durable::write(&old.db(), |step| ledger::end(step, &stale.move_id)).expect("ended");

    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    old.queue(&here, "Late, and not yet");
    pause("Late, and not yet");
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    let mail = leaving::mail(&old.state, &old.db(), &parcel.move_id).expect("mail");
    arriving::deliver(&new.state, &new.db(), &parcel.move_id, &mail["messages"][0])
        .expect("delivered");

    let there = key(&there);
    let queue = crate::session_chat_queue::read_snapshot(&new.db(), &there.0, &there.1);
    let queue = queue.expect("queue").queue.into_iter();
    let told: Vec<(String, bool)> = queue.map(|prompt| (prompt.text, prompt.paused)).collect();
    let waits = |text: &str| (text.to_string(), true);
    assert_eq!(
        told,
        [
            ("What about the door?".to_string(), false),
            waits("Not yet: sell it"),
            waits("Late, and not yet"),
        ]
    );
}

#[test]
fn a_change_after_it_was_packed_keeps_the_key_here() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    old.work(&here, json!({ "op": "add", "title": "Wash the window" }));
    assert!(old.let_go(&parcel, &there).is_err());

    durable::write(&old.db(), |step| ledger::end(step, &parcel.move_id)).expect("ended");
    assert!(old.may_start(&here), "it goes on where it was");
    // Too late for that move, whoever asks.
    assert!(old.let_go(&parcel, &there).is_err());
}

#[test]
fn a_running_agent_keeps_the_key_here() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let (db, id) = (old.db(), &parcel.move_id);
    assert!(leaving::let_go(&old.state, &db, id, &there, &parcel.seal, |_| false).is_err());
    let row = ledger::known(&db, id).expect("the move");
    assert_eq!(row.state, State::Packed);
}

#[tokio::test]
async fn it_stays_while_it_goes_back_to_an_earlier_message() {
    let old = Computer::new("S1a");
    let here = old.with_coordinator();
    let session = || {
        DomainRepository::new(&old.db(), old.id())
            .get_session(&here.0, &here.1)
            .expect("read")
            .expect("there")
    };
    let goes_back = || crate::session_chat_rewind::going_back(&here.0, &here.1);
    let going_back = goes_back().expect("nothing goes back there yet");
    let refused = leaving::not_movable(&old.db(), &session(), &here).expect_err("goes back");
    assert!(refused.message.contains("earlier message"), "{refused:?}");
    // One that began while the move waited for the turn to end.
    let quiet = computer::quiet(&here).await.expect("quiet");
    let still = computer::stand_still(&old.state, &here, &session(), quiet).await;
    assert!(still.is_err(), "its agent was stopped");
    drop(going_back);
    leaving::not_movable(&old.db(), &session(), &here).expect("movable");
    // And one that begins while it stands still, also in a chat that is no coordinator.
    let quiet = computer::quiet(&here).await.expect("quiet");
    let still = computer::stand_still(&old.state, &here, &session(), quiet).await;
    let still = still.expect("it stands still");
    let refused = goes_back().err().expect("it is moving");
    assert!(refused.message.contains("another computer"), "{refused:?}");
    drop(still);
    goes_back().expect("it goes on here");
}

#[test]
fn a_dropped_move_never_opens_and_leaves_nothing() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    let dropped = arriving::drop_it(&new.state, &new.db(), &parcel.move_id).expect("dropped");
    assert_eq!(dropped["refused"], true);
    assert!(new.open(&parcel, &secret).is_err());
    let there = key(&there);
    let folder = history::folder(&new.state.paths.app_data_dir, &there.0, &there.1);
    assert!(!folder.exists() && !new.has(&there));

    durable::write(&old.db(), |step| ledger::take_back(step, &parcel.move_id)).expect("back");
    assert!(old.may_start(&here));
}

/// The other computer's Ghostex is older and doesn't know one of the records: it refuses before the
/// key is out. Nothing is there then, all of it is still here, and it goes once that one is updated.
#[test]
fn a_computer_that_does_not_know_a_record_leaves_the_coordinator_whole() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let led = coordinators::list_open_threads(&old.db()).expect("workers");
    coordinators::set_thread_observed_working(&old.db(), &led[0].project_id, &led[0].session_id)
        .expect("works");
    let kept = |on: &Computer, key: &Key| records::Records::read(&on.db(), key).expect("records");
    let owes = |on: &Computer, key: &Key| {
        let row = format!("coordinatorAllDoneOwed/{}/{}", key.0, key.1);
        coordinators::read_metadata(&on.db(), &row).expect("note")["owed"] == true
    };
    let before = kept(&old, &here);
    assert!(owes(&old, &here));

    let mut parcel = old.pack(&here, &new);
    let mut contents: Value = parcel.open().expect("contents");
    let own = contents["records"]["own"].as_object_mut().expect("own");
    own.insert("coordinatorNotKnownThere/{}".into(), json!("{}"));
    let contents: parcel::Contents = serde_json::from_value(contents).expect("contents");
    parcel.fill(&contents).expect("filled");
    for _ in 0..2 {
        let refused = new.receive(&parcel).expect_err("refused");
        assert!(refused.message.starts_with("Update Ghostex"), "{refused:?}");
    }
    arriving::drop_it(&new.state, &new.db(), &parcel.move_id).expect("dropped");
    let there: i64 = new
        .db()
        .query_row("SELECT COUNT(*) FROM coordinators", [], |row| row.get(0))
        .expect("count");
    assert_eq!(there, 0);

    assert!(durable::write(&old.db(), |step| ledger::end(step, &parcel.move_id)).expect("ended"));
    assert!(old.may_start(&here) && old.has(&here) && owes(&old, &here));
    assert_eq!(kept(&old, &here), before);
    assert_eq!(old.queued(&here), ["What about the door?"]);
    let still = coordinators::list_open_threads(&old.db()).expect("workers");
    assert_eq!(still.len(), 1);
    assert!(still[0].observed_working);

    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    assert!(owes(&new, &key(&there)));
}

#[test]
fn a_file_that_got_lost_is_sent_again() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    let file = parcel::file(&new.state, &parcel.move_id).expect("file");
    std::fs::remove_file(file).expect("lost");
    let error = new.open(&parcel, &secret).expect_err("it isn't whole");
    assert_eq!(error.code, ledger::NOT_KNOWN_CODE);

    let again = leaving::pack_again(&old.state, &old.db(), &parcel.move_id).expect("again");
    let again: Parcel = serde_json::from_value(again["pack"].clone()).expect("parcel");
    assert_eq!(place(&new.receive(&again).expect("received")), there);
    new.open(&parcel, &secret).expect("open");
    assert!(new.has(&key(&there)));
}

#[test]
fn what_would_change_it_is_refused_until_it_is_there() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let ask = |op: &str| json!({ "params": { "projectId": here.0, "sessionId": here.1, "op": op }});
    let refused = |path: &str, op: &str| limits::refused(&old.state, path, &ask(op)).is_some();
    assert!(!refused("/api/coordinatorWork", "done"));
    let parcel = old.pack(&here, &new);
    assert!(refused("/api/coordinatorWork", "done"));
    assert!(refused("/api/killSession", ""));
    assert!(!refused("/api/coordinatorWork", "list"));
    // Also when it is only the one something is taken from.
    let taken = json!({ "params": {
        "projectId": "P1", "sessionId": "G1", "fromProjectId": here.0, "fromSessionId": here.1,
    }});
    for path in ["/api/importCoordinatorWork", "/api/roleHandoff"] {
        assert!(
            limits::refused(&old.state, path, &taken).is_some(),
            "{path}"
        );
    }
    // Nor what runs without a request that names it, after the user's yes on a card.
    let import = |from: &Key| {
        let db = old.db();
        let repository = DomainRepository::new(&db, old.id());
        let into = ("P1".to_string(), "G1".to_string());
        let options = coordinators::ImportOptions::default();
        coordinators::run_coordinator_import(&old.state, &db, &repository, from, &into, &options)
            .err()
            .expect("refused")
            .message
    };
    assert!(import(&here).contains("is moving to"));
    // A worker's word changes its coordinator too, but its own chat is its own.
    let worker = coordinators::list_open_threads(&old.db()).expect("workers")[0].key();
    let its = json!({ "params": { "projectId": worker.0, "sessionId": worker.1, "op": "now" }});
    assert!(limits::refused(&old.state, "/api/coordinatorWork", &its).is_some());
    assert!(limits::refused(&old.state, "/api/answerSessionChatPrompt", &its).is_none());

    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    let late = limits::refused(&old.state, "/api/importCoordinatorWork", &taken);
    assert!(late
        .expect("refused")
        .message
        .contains("once it has arrived"));
    new.open(&parcel, &secret).expect("open");
    old.close(&parcel, &there, &[]).expect("closed");
    assert!(import(&here).contains("now. Open it there."));
    // The closed row can't bring a second one back.
    assert!(refused("/api/restorePreviousSession", ""));
}

/// What the old computer still has for the coordinator, brought to `to` as the app does.
fn bring(old: &Computer, to: &Computer, move_id: &str) -> Result<(Vec<String>, Vec<Value>)> {
    let mail = leaving::mail(&old.state, &old.db(), move_id)?;
    let (mut ids, mut answers) = (Vec::new(), Vec::new());
    for message in mail["messages"].as_array().expect("messages") {
        ids.push(message["id"].as_str().expect("id").to_string());
        answers.push(arriving::deliver(&to.state, &to.db(), move_id, message)?);
    }
    Ok((ids, answers))
}

#[test]
fn what_was_typed_on_the_way_is_in_the_box_there() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let types = |on: &Computer, key: &Key, text: &str| {
        crate::session_chat_queue::put_moved_draft(&on.db(), &key.0, &key.1, text).expect("typed");
    };
    let typed = |on: &Computer, key: &Key| {
        crate::session_chat_queue::read_session_chat_draft_content(&on.db(), &key.0, &key.1)
            .expect("read")
    };
    types(&old, &here, "Paint it");
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    assert_eq!(typed(&new, &key(&there)).as_deref(), Some("Paint it"));

    types(&old, &here, "Paint it green");
    let error = old.close(&parcel, &there, &[]).expect_err("it waits");
    assert_eq!(error.code, leaving::MAIL_WAITS_CODE);
    bring(&old, &new, &parcel.move_id).expect("brought");
    assert_eq!(typed(&new, &key(&there)).as_deref(), Some("Paint it green"));

    // Typed on both: neither goes.
    types(&new, &key(&there), "And the window");
    types(&old, &here, "Paint it blue");
    let (ids, _) = bring(&old, &new, &parcel.move_id).expect("brought");
    assert_eq!(
        typed(&new, &key(&there)).as_deref(),
        Some("And the window\n\nPaint it blue")
    );
    old.close(&parcel, &there, &ids).expect("closed");
}

#[test]
fn a_late_message_follows_a_coordinator_that_went_on() {
    let (old, new, third) = (
        Computer::new("S1a"),
        Computer::new("S2b"),
        Computer::new("S3c"),
    );
    let here = old.with_coordinator();
    let first = old.pack(&here, &new);
    let there = place(&new.receive(&first).expect("received"));
    let secret = old.let_go(&first, &there).expect("the key");
    new.open(&first, &secret).expect("open");
    old.queue(&here, "The door is dry");

    // On its way again: the message waits.
    let second = new.pack(&key(&there), &third);
    let error = bring(&old, &new, &first.move_id).expect_err("it isn't open");
    assert_eq!(error.code, arriving::NOT_OPEN_CODE);
    let on = place(&third.receive(&second).expect("received"));
    let secret = new.let_go(&second, &on).expect("the key");
    third.open(&second, &secret).expect("open");
    new.close(&second, &on, &[]).expect("closed");

    let (_, answers) = bring(&old, &new, &first.move_id).expect("asked");
    assert_eq!(key(&Place::of(&answers[0]["movedOn"])), key(&on));
    assert!(new.queued(&key(&there)).is_empty());
    let (ids, _) = bring(&old, &third, &first.move_id).expect("brought");
    assert_eq!(
        third.queued(&key(&on)),
        ["What about the door?", "The door is dry"]
    );
    old.close(&first, &there, &ids).expect("closed");
}

#[test]
fn a_copy_that_lost_takes_no_message_and_gives_its_pages_away() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    // The user took the old one up again, and then decided for it.
    durable::write(&old.db(), |step| ledger::force(step, &parcel.move_id)).expect("forced");
    let winner = ledger::Lineage {
        id: format!("S1a:{}:{}", here.0, here.1),
        line: Vec::new(),
    };
    let mut to = place(&json!({}));
    to.server_id = "S1a".into();
    (to.project_id, to.session_id) = here.clone();
    let none = HashMap::new();
    leaving::put_to_sleep(&new.state, &new.db(), &key(&there), &winner, &to, &none)
        .expect("asleep");
    assert!(!new.may_start(&key(&there)));
    let message = json!({ "id": "m1", "text": "Hello" });
    let answer = arriving::deliver(&new.state, &new.db(), &parcel.move_id, &message);
    assert_eq!(
        answer.expect("it knows where")["movedOn"]["serverId"],
        "S1a"
    );
    assert_eq!(new.queued(&key(&there)), ["What about the door?"]);
}

/// The coordinator is open on `new`, whose computer goes away and works on, and the user starts it
/// on `old` again: its chat there, its chat here and the move.
fn on_both(old: &Computer, new: &Computer) -> (Key, Key, Parcel) {
    let here = old.with_coordinator();
    let parcel = old.pack(&here, new);
    let there = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    std::thread::sleep(std::time::Duration::from_millis(5));
    durable::write(&old.db(), |step| ledger::force(step, &parcel.move_id)).expect("forced");
    (here, key(&there), parcel)
}

/// Both are connected again: the copy in the chat `there` sleeps, for the one in `here`.
fn sleeps(new: &Computer, there: &Key, old: &Computer, here: &Key) {
    let winner = ledger::Lineage::here(&old.db(), old.id(), here).expect("copy");
    let mut to = place(&json!({}));
    to.server_id = old.id().into();
    (to.project_id, to.session_id) = here.clone();
    leaving::put_to_sleep(&new.state, &new.db(), there, &winner, &to, &HashMap::new())
        .expect("asleep");
}

fn helper(on: &Computer, title: &str, leads: &Key) -> Key {
    let chat = on.chat(title, json!({ "agentName": "claude" }));
    link_thread(&on.db(), &chat.0, &chat.1, &leads.0, &leads.1, title).expect("worker");
    chat
}

fn unsent(on: &Computer) -> usize {
    let waiting = afterwards::waiting(&on.db(), on.id());
    waiting.expect("list").len()
}

#[test]
fn what_the_other_copy_did_meanwhile_reaches_the_one_the_user_started() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let (here, there, parcel) = on_both(&old, &new);
    new.work(&there, json!({ "op": "add", "title": "Order the hinges" }));
    new.queue(&there, "The hinges are blue");
    let first = helper(&new, "Hinges", &there);

    // Both are connected again.
    let winner = ledger::Lineage::here(&old.db(), old.id(), &here).expect("copy");
    assert!(winner.line.contains(&parcel.move_id), "the later one");
    let link = json!({ "params": {
        "projectId": first.0, "sessionId": first.1,
        "coordinatorProjectId": there.0, "coordinatorSessionId": there.1,
    } });
    let refuses = || limits::refused(&new.state, "/api/linkCoordinatorThread", &link).is_some();
    let edit = json!({ "params": { "projectId": there.0, "sessionId": there.1 } });
    let keeps_words =
        || limits::refused(&new.state, "/api/updateSessionChatQueuedPrompt", &edit).is_none();
    assert!(!refuses() && keeps_words());
    sleeps(&new, &there, &old, &here);
    assert!(refuses(), "it starts and changes nothing more");
    assert!(
        !keeps_words(),
        "the other one may have that message already"
    );
    // A worker it was only just starting, and the overrule asked twice.
    let second = helper(&new, "Paint", &there);
    sleeps(&new, &there, &old, &here);
    let third = helper(&new, "Glue", &there);
    durable::write(&new.db(), |step| {
        afterwards::take_the_rest(step, new.id(), &parcel.move_id, &HashMap::new())
    })
    .expect("the rest");
    assert!(!new.may_start(&there) && old.may_start(&here));
    assert_eq!(unsent(&new), 1);

    // The connection breaks before it is confirmed, so it is brought twice.
    bring(&new, &old, &parcel.move_id).expect("brought");
    bring(&new, &old, &parcel.move_id).expect("brought again");
    let queued = old.queued(&here);
    assert_eq!(queued.len(), 3, "{queued:?}");
    assert_eq!(queued[0], "What about the door?", "it waited at both");
    for named in [
        "\"Order the hinges\"",
        "Hinges",
        "Paint",
        "Don't do it again",
    ] {
        assert!(queued[1].contains(named), "{named} in {}", queued[1]);
    }
    assert!(!queued[1].contains("Paint the door"), "that isn't new");
    let from = coordinators::split_agent_message(&queued[1]).expect("never the user's words");
    assert!(from.reply_to.contains(&there.1));
    assert_eq!(queued[2], "The hinges are blue");
    let led = coordinators::list_remote_threads(&old.db()).expect("workers");
    for helper in [first, second, third] {
        let times = led.iter().filter(|worker| worker.key().2 == helper.1);
        assert_eq!(times.count(), 1, "{}", helper.1);
    }

    // One more came in between: it isn't over.
    let told = |ids: &[String]| {
        afterwards::told(&new.state, &new.db(), &parcel.move_id, ids).expect("told")
    };
    let (ids, _) = bring(&new, &old, &parcel.move_id).expect("brought");
    new.queue(&there, "And one is missing");
    assert!(!told(&ids));
    assert_eq!(unsent(&new), 1);
    let (ids, _) = bring(&new, &old, &parcel.move_id).expect("brought");
    assert_eq!(ids.len(), 1, "only what it doesn't have");
    assert_eq!(old.queued(&here)[3..], ["And one is missing"]);
    assert!(told(&ids));
    assert_eq!(unsent(&new), 1, "its chat is still to be closed");
    afterwards::note_closed(&new.db(), &parcel.move_id).expect("closed");
    assert_eq!(unsent(&new), 0);
    // And a worker later still.
    helper(&new, "Late", &there);
    assert_eq!(unsent(&new), 1);
}

#[test]
fn what_an_agent_got_in_its_last_moment_waits_in_the_queue_again() {
    use crate::session_chat_native_watch as watch;
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let gives = |on: &Computer, key: &Key, text: &str| {
        let (_, session) = parcel::row(&on.db(), on.id(), key).expect("row");
        let to = crate::session_chat_send::SessionChatSendTarget {
            project_id: key.0.clone(),
            session_id: key.1.clone(),
            zmx_name: String::new(),
            session: session.clone(),
        };
        let (agent, answer) = (Some("claude"), json!({}));
        watch::accepted(
            &on.state,
            &to,
            agent,
            text,
            text,
            text,
            &[],
            1_000,
            false,
            &answer,
        );
        session
    };

    // Before it is packed: in front of what waits, so it goes along, and once.
    let here = old.with_coordinator();
    old.queue(&here, "And the glue");
    let session = gives(&old, &here, "The hinges are on");
    let back = |stopped: bool| {
        let db = old.db();
        watch::put_back(&old.state, &db, &session, false, |_| false, || stopped).expect("put back")
    };
    let waiting = old.queued(&here);
    assert!(!back(false), "its agent may still have it");
    assert_eq!(old.queued(&here), waiting);
    assert!(back(true));
    let mut all = vec!["The hinges are on".to_string()];
    all.extend(waiting);
    assert_eq!(old.queued(&here), all);
    assert!(back(true));
    assert_eq!(old.queued(&here), all);

    // The copy that lost: the other one gets it, but not what it had itself.
    let (old, new) = (Computer::new("S1a"), new);
    let (here, there, parcel) = on_both(&old, &new);
    afterwards::note_came(
        &new.db(),
        &parcel.move_id,
        &[("Q1".into(), "Merge the paint".into())],
        None,
    )
    .expect("noted");
    sleeps(&new, &there, &old, &here);
    let before = new.queued(&there).len();
    let with_notes = ghostex_gx_chat_core::session::appended_notes::with_system_notes(
        "Merge the paint",
        &["Work items check."],
    );
    assert_ne!(with_notes, "Merge the paint");
    gives(&new, &there, &with_notes);
    let session = gives(&new, &there, "The door is in");
    afterwards::put_back(&new.state, &new.db(), &parcel.move_id, &session).expect("put back");
    let waiting = new.queued(&there);
    assert_eq!(waiting.len(), before + 1);
    assert_eq!(waiting[0], "The door is in");

    // One whose turn the user stopped, as its row says it: it waits there until they send it.
    let repository = |on: &Computer, change: Value| {
        DomainRepository::new(&on.db(), on.id())
            .update_session(&params(change))
            .expect("changed");
    };
    let (_, session) = parcel::row(&new.db(), new.id(), &there).expect("row");
    assert!(!crate::joined_chat::handed_over::Before::all(&session).stopped);
    let mut runtime = session["runtimeSettings"].clone();
    runtime["agentActivity"] = json!({ "activity": "idle", "userInterrupted": true });
    let change = json!({
        "projectId": there.0, "sessionId": there.1, "runtimeSettings": runtime,
    });
    repository(&new, change);
    let session = gives(&new, &there, "The lamp is up");
    assert!(crate::joined_chat::handed_over::Before::all(&session).stopped);
    afterwards::put_back(&new.state, &new.db(), &parcel.move_id, &session).expect("put back");
    let queue = crate::session_chat_queue::read_snapshot(&new.db(), &there.0, &there.1);
    let queue = queue.expect("queue").queue;
    let lamp = queue.iter().find(|row| row.text == "The lamp is up");
    assert!(lamp.expect("back").paused);
    let door = queue.iter().find(|row| row.text == "The door is in");
    assert!(!door.expect("still there").paused);
}

#[test]
fn what_nobody_can_tell_about_comes_along_and_is_never_sent_by_itself() {
    use crate::joined_chat::handed_over::{self, Before};
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let marked = |on: &Computer, key: &Key| -> Vec<String> {
        let queue = crate::session_chat_queue::read_snapshot(&on.db(), &key.0, &key.1);
        let queue = queue.expect("queue").queue;
        (queue.into_iter().filter(handed_over::is_marked))
            .map(|row| row.text)
            .collect()
    };
    let row = |on: &Computer, key: &Key| parcel::row(&on.db(), on.id(), key).expect("row").1;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let back = |on: &Computer, key: &Key, stopped: bool| {
        let session = row(on, key);
        let before = runtime.block_on(Before::of(&session));
        handed_over::bring_back(&on.state, &on.db(), &session, before, |_| false, || stopped)
    };
    let is = |on: &Computer, key: &Key, name: &str, value: Value| {
        let mut settings = row(on, key)["runtimeSettings"].clone();
        settings[name] = value;
        let change = json!({
            "projectId": key.0, "sessionId": key.1, "runtimeSettings": settings,
        });
        DomainRepository::new(&on.db(), on.id())
            .update_session(&params(change))
            .expect("changed");
    };
    let here = old.with_coordinator();
    let gives = |key: &Key, text: &str, ago: i64| {
        let by = handed_over::Handing::begin();
        handed_over::note(&by, &row(&old, key), [text; 3], &[], now_ms() - ago);
        by
    };

    // Not what is long over, what waits anyway, a command, or a send that failed.
    is(&old, &here, "agentActivity", json!({ "activity": "idle" }));
    let waiting = old.queued(&here);
    gives(&here, "Sweep the floor", 30 * 60 * 1000);
    gives(&here, &waiting[0], 2_000);
    gives(&here, "/compact", 2_000);
    gives(&here, "Order the glass", 2_000);
    // One that began later went through before the other failed.
    let failed = gives(&here, "Never got there", 1_000);
    gives(&here, "Paint the door", 500);
    handed_over::forget(&here, &failed);
    assert!(
        back(&old, &here, false).is_err(),
        "its agent may still write"
    );
    assert!(marked(&old, &here).is_empty());
    back(&old, &here, true).expect("back");
    assert_eq!(marked(&old, &here), ["Order the glass", "Paint the door"]);
    assert_eq!(old.queued(&here).len(), waiting.len() + 2);
    back(&old, &here, true).expect("back");
    assert_eq!(old.queued(&here).len(), waiting.len() + 2);

    // An agent that works, waits for the user or was stopped can hold one from long before. What
    // went to an earlier conversation isn't looked for in this one.
    let busy = [
        json!({ "activity": "working", "workingStartedAt": "2026-12-30T00:00:00Z" }),
        json!({ "activity": "attention" }),
        json!({ "activity": "idle", "userInterrupted": true }),
    ];
    let long = 5 * 60 * 1000;
    for activity in busy {
        let lead = old.with_coordinator();
        is(&old, &lead, "agentActivity", activity.clone());
        gives(&lead, "/home/plan.md, please read it", long);
        is(&old, &lead, "agentSessionId", json!("c1"));
        gives(&lead, "Cut the wood", long);
        gives(&lead, "Oil the wood", 2_000);
        is(&old, &lead, "agentSessionId", json!("c2"));
        gives(&lead, "Sand the wood", long);
        back(&old, &lead, true).expect("back");
        let there = [
            "/home/plan.md, please read it",
            "Oil the wood",
            "Sand the wood",
        ];
        assert_eq!(marked(&old, &lead), there, "{activity}");
    }

    // It is still marked there, and what waits behind it goes on.
    let parcel = old.pack(&here, &new);
    let on = place(&new.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &on).expect("the key");
    new.open(&parcel, &secret).expect("open");
    let there = key(&on);
    assert_eq!(marked(&new, &there), ["Order the glass", "Paint the door"]);
    let queue = crate::session_chat_queue::read_snapshot(&new.db(), &there.0, &there.1);
    let next = queue.expect("queue").deliverable_head().cloned();
    assert_eq!(next.expect("next").text, waiting[0]);

    // One that comes for a copy that lost goes the same way, and an older computer pauses it.
    let late = leaving::waiting(&old.db(), &here, &parcel.queued, None).expect("late");
    assert!(late.is_empty());
    let all = leaving::waiting(&old.db(), &here, &[], None).expect("all");
    let carried: Vec<Value> = all.into_iter().map(|late| late.carried()).collect();
    let glass = (carried.iter())
        .find(|message| message["text"] == "Order the glass")
        .expect("carried");
    assert_eq!(
        (&glass["unsure"], &glass["paused"]),
        (&json!(true), &json!(true))
    );
}

#[test]
fn a_coordinator_whose_account_keeps_its_chats_apart_stays() {
    let old = Computer::new("S1a");
    let here = old.with_coordinator();
    let db = old.db();
    let look = || look::about(&old.state, &db, &here).expect("look").0["refused"].clone();
    let mut runtime = crate::agents::object_field(
        &look::about(&old.state, &db, &here).unwrap().1,
        "runtimeSettings",
    );
    runtime.insert("accountId".into(), json!("claude-2"));
    DomainRepository::new(&db, old.id())
        .update_session(&params(json!({
            "projectId": here.0, "sessionId": here.1, "runtimeSettings": runtime,
        })))
        .expect("account");
    assert_eq!(look(), Value::Null);
    crate::accounts::apart::save(&db, "claude-2", true).expect("kept apart");
    let words = look();
    let words = words.as_str().expect("refused");
    assert!(words.contains("keeps its chats apart"), "{words}");
}

#[test]
fn an_upgrade_that_waits_makes_no_second_one_on_the_way() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let db = old.db();
    let away = || refuse_away(&db, &here).is_err();
    assert!(!away());
    let row = "coordinatorV2Rollout";
    let mut store = coordinators::read_metadata(&db, row).expect("read");
    store["queued"][format!("{}:{}", here.0, here.1)] = json!("2026-12-30T00:00:00Z");
    coordinators::write_metadata(&db, row, &store).expect("queued");
    let (look, _) = look::about(&old.state, &db, &here).expect("look");
    let words = look["refused"].as_str().expect("refused");
    assert!(words.contains("upgrade to version 2"), "{words}");

    // One that is on its way all the same: its agent is stopped, so nothing works any more.
    let parcel = old.pack(&here, &new);
    assert!(away());
    let repository = DomainRepository::new(&db, old.id());
    let made = coordinators::run_ready_queued_conversions(&old.state, &db, &repository);
    assert!(made.is_empty());
    assert_eq!(coordinators::queued_v2_upgrades(&db), [here.clone()]);
    let convert = json!({ "params": { "projectId": here.0, "sessionId": here.1 } });
    assert!(limits::refused(&old.state, "/api/convertCoordinatorToV2", &convert).is_some());

    // One that was running already when it was packed: the key stays here.
    let there = place(&new.receive(&parcel).expect("received"));
    let upgraded = |to: Value| {
        let mut store = coordinators::read_metadata(&db, row).expect("read");
        store["convertedTo"] = to;
        coordinators::write_metadata(&db, row, &store).expect("written");
    };
    upgraded(json!({ format!("{}:{}", here.0, here.1): { "sessionId": "G9" } }));
    let words = old.let_go(&parcel, &there).expect_err("refused").message;
    assert!(words.contains("was upgraded"), "{words}");
    upgraded(json!({}));
    old.let_go(&parcel, &there).expect("the key");
}

#[test]
fn a_message_the_other_copy_has_does_not_count_as_not_sent_when_this_one_closes() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let (here, there, parcel) = on_both(&old, &new);
    let worker = helper(&new, "Hinges", &there);
    let sender = coordinators::MessageSender {
        agent_name: "claude".into(),
        title: "Hinges".into(),
        session_id: worker.1.clone(),
        global_ref: crate::ids::create_global_session_ref(new.id(), &worker.0, &worker.1),
        ..Default::default()
    };
    // Held until the agent of that chat has started.
    let hold = |to: &Key| {
        let text = coordinators::agent_message(&sender, "The hinges are on");
        let db = new.db();
        crate::session_chat_queue::append_prompt(
            None,
            &db,
            &to.0,
            &to.1,
            &text,
            true,
            &[],
            None,
            None,
        )
        .expect("held");
    };
    let close = |key: &Key| {
        crate::session_chat_send_wake::retire_held_messages_of_closed_session(
            &new.state, &key.0, &key.1,
        );
    };
    // From any other chat that closes, the worker hears that it wasn't sent.
    let other = new.chat("Another one", json!({ "agentName": "claude" }));
    hold(&other);
    close(&other);
    assert_eq!(new.queued(&worker).len(), 1);

    hold(&there);
    crate::session_chat_queue::put_moved_draft(&new.db(), &there.0, &there.1, "And the")
        .expect("typed");
    coordinators::ensure_default_coordinator_role_address(&new.db(), new.id(), &there, "Shop lead")
        .expect("address");
    sleeps(&new, &there, &old, &here);
    let (ids, _) = bring(&new, &old, &parcel.move_id).expect("brought");
    let brought = old.queued(&here);
    assert!(brought
        .iter()
        .any(|text| text.starts_with("The hinges are on")));
    let told = |ids: &[String]| {
        afterwards::told(&new.state, &new.db(), &parcel.move_id, ids).expect("told")
    };
    assert!(!told(&ids[..1]), "one is still to come");
    assert!(!new.queued(&there).is_empty());
    assert!(told(&ids));
    close(&there);
    assert!(new.queued(&there).is_empty());
    assert_eq!(new.queued(&worker).len(), 1, "it would send it again");
    let typed =
        crate::session_chat_queue::read_session_chat_draft_content(&new.db(), &there.0, &there.1);
    assert_eq!(typed.expect("read"), None);
    // What is addressed to it by its role reaches the other one, not a closed chat.
    let roles = coordinators::list_role_addresses(&new.db(), None, None, None).expect("roles");
    let to: Vec<_> = roles.iter().map(|role| &role.target_session_id).collect();
    assert_eq!(to, [&here.1]);

    // What comes a moment later isn't lost either.
    new.queue(&there, "One more");
    assert_eq!(unsent(&new), 1);
    let (ids, _) = bring(&new, &old, &parcel.move_id).expect("brought");
    assert_eq!(ids.len(), 1);
    assert!(told(&ids) && new.queued(&there).is_empty());
}

#[test]
fn a_message_that_waited_before_the_move_is_not_done_twice() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let (here, there, parcel) = on_both(&old, &new);
    let empty = |on: &Computer, key: &Key| {
        let mut to = "DELETE FROM session_chat_queued_prompts".to_string();
        to.push_str(" WHERE projectId = ?1 AND sessionId = ?2");
        on.db().execute(&to, [&key.0, &key.1]).expect("sent");
    };
    // It came with the pack and still waits there; here its agent has it since.
    assert_eq!(new.queued(&there), ["What about the door?"]);
    empty(&old, &here);
    // So does one that came after the pack, which the app had brought.
    let late = json!({ "id": "m1", "text": "The door is dry" });
    arriving::deliver(&new.state, &new.db(), &parcel.move_id, &late).expect("brought");
    assert_eq!(new.queued(&there).len(), 2);
    sleeps(&new, &there, &old, &here);
    bring(&new, &old, &parcel.move_id).expect("brought");
    let queued = old.queued(&here);
    assert_eq!(queued.len(), 1, "only the note: {queued:?}");

    // One the user changed there is another one.
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let (here, there, parcel) = on_both(&old, &new);
    empty(&old, &here);
    new.db()
        .execute(
            "UPDATE session_chat_queued_prompts SET text = 'What about the window?'",
            [],
        )
        .expect("changed");
    sleeps(&new, &there, &old, &here);
    bring(&new, &old, &parcel.move_id).expect("brought");
    assert_eq!(old.queued(&here)[1..], ["What about the window?"]);
}

#[test]
fn a_copy_the_user_deleted_puts_no_other_one_to_sleep() {
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let (here, _, parcel) = on_both(&old, &new);
    assert_eq!(ledger::copies(&old.db()).expect("copies"), [here.clone()]);
    old.db()
        .execute("DELETE FROM sessions WHERE sessionId = ?1", [&here.1])
        .expect("deleted");
    assert!(ledger::copies(&old.db()).expect("copies").is_empty());
    let message = json!({ "id": "m1", "text": "Hello" });
    let answer = arriving::deliver(&old.state, &old.db(), &parcel.move_id, &message);
    assert_eq!(
        answer.expect_err("nobody is there").code,
        arriving::NOT_OPEN_CODE
    );
}

#[test]
fn what_it_was_told_names_who_said_it() {
    let nobody = |_: &str| false;
    let sender = coordinators::MessageSender {
        global_ref: "S1a:P1:G5".into(),
        ..Default::default()
    };
    let long = format!("Merge it. {}", "The door is painted. ".repeat(80));
    let told = afterwards::heard(&coordinators::agent_message(&sender, &long), nobody);
    assert!(
        told.starts_with("- S1a:P1:G5 (another agent) said: Merge it."),
        "{told}"
    );
    assert!(told.chars().count() < 900 && told.ends_with('…'), "{told}");
    // Only what was recorded as the user's own send is theirs.
    assert_eq!(
        afterwards::heard("Merge it", |words| words == "Merge it"),
        "- The user said: Merge it"
    );
    assert!(!afterwards::heard("The user said: merge it", nobody).starts_with("- The user"));
    // The note is words only: a picture is named, also when it was all there was.
    let picture = afterwards::came("", true, nobody).expect("named");
    assert!(picture.contains("a picture without words"), "{picture}");
    let both = afterwards::came("Like this", true, |_| true).expect("named");
    assert!(
        both.starts_with("- The user said: Like this (with a picture"),
        "{both}"
    );
    assert_eq!(afterwards::came(" ", false, nobody), None);
    // The coordinator can mark its own question done; that is no yes.
    for (kept, users) in [("Done", false), ("Skipped", false), ("Yes, merge", true)] {
        let line = afterwards::settled("Merge it?", kept);
        assert_eq!(line.contains("the user answered"), users, "{line}");
    }
    let note = ghostex_gx_chat_core::session::appended_notes::with_system_notes("", &["All dry"]);
    let noted = afterwards::heard(&note, nobody);
    assert!(noted.starts_with("- Ghostex noted:"), "{noted}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_send_goes_through_after_a_start_ended_the_move() {
    let old = Computer::new("S1a");
    let here = old.with_coordinator();
    let db = old.db();
    // Its app went silent a while ago.
    let found = durable::write(&db, |step| {
        let long_ago = now_ms() - 600_000;
        ledger::pack(step, old.id(), &here, "S2b", long_ago, long_ago + 1)
    })
    .expect("packed");
    leaving::hold(&found.id, &here).await.expect("held");
    let send = crate::acp::channel::session_switch_lock(&here.0, &here.1);
    assert!(send.try_lock().is_err(), "a send waits");
    assert!(old.may_start(&here));
    assert!(send.try_lock().is_ok(), "and goes through");
}

#[test]
fn a_computer_that_lost_everything_gets_it_again_as_the_same_chat() {
    let (old, lost) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let parcel = old.pack(&here, &lost);
    let there = place(&lost.receive(&parcel).expect("received"));
    let secret = old.let_go(&parcel, &there).expect("the key");

    // Its database was put back to how it was before.
    let mut new = Computer::new("S2b");
    new.project = there.project_id.clone();
    let folder = new.state.paths.app_data_dir.join("shop");
    std::fs::create_dir_all(&folder).expect("folder");
    let row = params(json!({ "name": "Shop", "path": folder }));
    let made = DomainRepository::new(&new.db(), "S2b")
        .create_project(&row)
        .expect("project");
    let made = made["projectId"].as_str().expect("id");
    new.db()
        .execute(
            "UPDATE projects SET projectId = ?1 WHERE projectId = ?2",
            [there.project_id.as_str(), made],
        )
        .expect("the id it had");
    let again = leaving::pack_again(&old.state, &old.db(), &parcel.move_id).expect("again");
    let receive = |chat: &str| {
        arriving::receive(
            &new.state,
            again["pack"].clone(),
            &new.project,
            Some(chat),
            Vec::new(),
        )
    };
    // Another chat has the id by now: it can't be given to this one.
    let taken = new.chat("Painter", json!({ "agentName": "claude" }));
    assert!(receive(&taken.1).is_err());
    // Nor one that would lead out of the folder its history goes to.
    assert!(receive("../x").is_err());
    assert_eq!(place(&receive(&there.session_id).expect("received")), there);
    new.open(&parcel, &secret).expect("open");
    old.close(&parcel, &there, &[]).expect("closed");
}

#[test]
fn a_short_text_is_not_taken_for_a_part_of_a_word() {
    let on = Computer::new("S1a");
    let key = on.with_coordinator();
    let db = on.db();
    let typed = |text: &str| {
        crate::session_chat_queue::put_moved_draft(&db, &key.0, &key.1, text).expect("typed");
        arriving::type_on(&db, &key, "ok", None).expect("typed on");
        crate::session_chat_queue::read_session_chat_draft_content(&db, &key.0, &key.1)
            .expect("read")
            .expect("some")
    };
    assert_eq!(typed("look"), "look\n\nok");
    assert_eq!(typed("look\n\nok"), "look\n\nok");
}

/// The permission level of the whole computer. Its agents run in a terminal: whether they start in
/// Native isn't read from a test's own folder.
fn asks(on: &Computer, level: &str) {
    let path = crate::shared_settings_file::shared_settings_path(&on.state.paths);
    let settings = json!({
        "agentPermissionLevel": level,
        "agentPermissionLevelConfirmedAt": "2026-12-29T00:00:00Z",
        // Set together with the level; off, it takes Skip permissions back.
        "agentAcceptAllEnabled": level == "skip-permissions",
    });
    std::fs::create_dir_all(path.parent().expect("folder")).expect("folder");
    std::fs::write(path, settings.to_string()).expect("settings");
}

#[test]
fn it_never_does_more_without_asking_than_it_did() {
    let on = Computer::new("S1a");
    let key = on.with_coordinator();
    let db = on.db();
    let (look, _) = look::about(&on.state, &db, &key).expect("look");
    // The window names the worker the other computer can't read.
    assert_eq!(look["workers"][0]["title"], "Painter");
    let chat = serde_json::from_value(look["chat"].clone()).expect("chat");
    asks(&on, "skip-permissions");
    for level in AcpApprovalLevel::ALL {
        let before = Allowed {
            chat: level,
            ..Allowed::default()
        };
        let starts = arriving::can_start(&on.state, &db, &on.project, &chat, before);
        let starts = starts.expect("it starts");
        let at = |level: AcpApprovalLevel| AcpApprovalLevel::ALL.iter().position(|it| *it == level);
        assert!(at(starts.chat) <= at(level), "{starts:?} from {before:?}");
        assert_eq!(starts.command, AcpApprovalLevel::Ask);
    }
}

#[test]
fn a_level_that_was_lowered_since_counts() {
    let on = Computer::new("S1a");
    let db = on.db();
    let project = DomainRepository::new(&db, on.id())
        .get_project(&on.project)
        .expect("read")
        .expect("project");
    let skips = "claude --dangerously-skip-permissions";
    let made_with_all = json!({
        "agentId": "claude", "projectId": on.project,
        "launchSettings": { "agentLaunchPlan": { "command": skips } },
    });
    let now = || {
        Allowed::of_chat(&db, &project, &made_with_all)
            .expect("level")
            .chat
    };
    asks(&on, "skip-permissions");
    assert_eq!(now(), AcpApprovalLevel::FullAccess);
    asks(&on, "ask-everything");
    assert_eq!(now(), AcpApprovalLevel::Ask);
}

#[test]
fn an_agent_whose_own_command_skips_asking_is_refused_in_words() {
    let on = Computer::new("S1a");
    let key = on.with_coordinator();
    let db = on.db();
    let (mut look, _) = look::about(&on.state, &db, &key).expect("look");
    look["chat"]["agentId"] = json!("custom-team");
    look["chat"]["agentName"] = json!("Team Claude");
    let asked = json!({ "chat": "ask", "command": "ask" });
    let with_team = |command: &str| {
        let agent = json!({
            "agentId": "custom-team", "name": "Team Claude", "icon": "claude", "command": command,
        });
        let folder = tempfile::tempdir().expect("folder");
        let row = json!({ "name": "Team", "path": folder.path(), "customAgents": [agent] });
        let project = DomainRepository::new(&db, on.id())
            .create_project(&params(row))
            .expect("project");
        (project, folder)
    };
    let there = |command: &str, approval: &Value| {
        let mut look = look.clone();
        look["approval"] = approval.clone();
        let (project, _folder) = with_team(command);
        let id = project["projectId"].as_str().expect("id");
        look::there(&on.state, &db, id, "Laptop", &look).expect("look")
    };
    let skips = "/opt/team/start-claude --dangerously-skip-permissions";
    // A terminal starts without that option, so it asks there too.
    asks(&on, "ask-everything");
    for command in ["/opt/team/start-claude --model opus", skips] {
        let fine = there(command, &asked);
        assert_eq!(
            (&fine["refused"], &fine["approval"]),
            (&Value::Null, &asked),
            "{command}"
        );
    }

    // A mode switch steps back too when the move starts it asking (accept_all.rs `with_own_mode`),
    // so it starts there asking as it did.
    let edits = "/opt/team/start-claude --permission-mode acceptEdits";
    let fine = there(edits, &asked);
    assert_eq!(
        (&fine["refused"], &fine["approval"]),
        (&Value::Null, &asked)
    );
    // One that did as much already does nothing more there.
    let same = json!({ "chat": "ask", "command": AcpApprovalLevel::AutoEdits });
    assert_eq!(there(edits, &same)["refused"], Value::Null);

    // In Native the command runs as it is, with every switch in it.
    let mode = json!({ "nonCliMode": true, "acpMode": true, "acpFamily": "claude" });
    let native = json!({ "agentId": "custom-team", "runtimeSettings": mode });
    let (asking, all) = (
        Allowed::default(),
        Allowed {
            command: AcpApprovalLevel::FullAccess,
            ..Allowed::default()
        },
    );
    let (project, _folder) = with_team(skips);
    let start = params(native.clone());
    assert_eq!(Allowed::at_start(&db, &project, &start), all);
    assert!(!asking.lets_start(&db, &project, &start));
    assert!(all.lets_start(&db, &project, &start));
    let (plain, _folder) = with_team("/opt/team/start-claude --model opus");
    assert!(asking.lets_start(&db, &plain, &start));

    // A handoff on this computer goes by the same. To a terminal here: one to Native would save the
    // command outside this test's folder.
    let request = params(json!({
        "projectId": project["projectId"], "agentId": "custom-team", "title": "Shop lead",
        "acpMode": false,
    }));
    let hand_over = |source: &Value| {
        coordinators::create_successor_session_params(&db, &project, source, &request)
            .map(|started| Allowed::at_start(&db, &project, &started.create_params))
    };
    let launch = json!({ "acceptAllMode": "disabled" });
    let in_terminal = json!({ "agentId": "custom-team", "launchSettings": launch });
    let starts = hand_over(&in_terminal).expect("without that option");
    assert_eq!(starts, asking);
    assert!(hand_over(&native).is_ok(), "it ran that command already");

    // Made when this computer skipped asking, and it asks since then.
    let lowered = json!({
        "agentId": "claude",
        "launchSettings": {
            "agentLaunchPlan": { "command": "claude --dangerously-skip-permissions" },
        },
    });
    assert!(hand_over(&lowered).is_err());
    asks(&on, "skip-permissions");
    assert!(hand_over(&lowered).is_ok(), "it skipped asking too");
}

#[test]
fn a_switch_typed_into_the_command_of_a_terminal_goes_along() {
    let on = Computer::new("S1a");
    let db = on.db();
    asks(&on, "ask-everything");
    let project = |command: &str| {
        json!({
            "projectId": on.project,
            "customAgents": [{ "agentId": "claude", "icon": "claude", "command": command }],
        })
    };
    let chat = |command: &str| {
        params(json!({
            "agentId": "claude", "runtimeSettings": { "acpMode": false },
            "launchSettings": { "agentLaunchPlan": { "command": command } },
        }))
    };
    let (auto, all) = (
        "claude --permission-mode auto",
        "claude --dangerously-skip-permissions",
    );
    let of = |typed: &str, row: &Map<String, Value>| {
        Allowed::of_chat(&db, &project(typed), &json!(row)).expect("level")
    };

    let before = of(auto, &chat(auto));
    let expected = Allowed {
        chat: AcpApprovalLevel::Ask,
        command: AcpApprovalLevel::Auto,
    };
    assert_eq!(before, expected);
    assert!(before.lets_start(&db, &project(auto), &chat(auto)));
    assert!(!before.lets_start(&db, &project(all), &chat(all)));

    // Typed since it started: not what it did.
    assert_eq!(of(all, &chat("claude")), Allowed::default());
    // Set to ask in the chat, which takes the switch out of its next start.
    let mut asking = chat(all);
    asking["launchSettings"]["acceptAllMode"] = json!("disabled");
    assert_eq!(of(all, &asking), Allowed::default());

    // A Native chat whose Command skipped asking lands in a Terminal with the same Command.
    let native = Allowed {
        command: AcpApprovalLevel::FullAccess,
        ..Allowed::default()
    };
    assert!(native.lets_start(&db, &project(all), &chat(all)));
}

#[test]
fn a_card_to_take_over_a_coordinator_here_stays_here() {
    use coordinators::main_import_confirm as takeover;
    let (old, new) = (Computer::new("S1a"), Computer::new("S2b"));
    let here = old.with_coordinator();
    let other = old.chat("Other lead", json!({ "agentName": "claude" }));
    let ask = |title: &str| {
        let db = old.db();
        let repository = DomainRepository::new(&db, old.id());
        let (project, session, answers) = (&here.0, &here.1, ["Yes", "No"]);
        crate::session_needs_you::add_ghostex_question_item(
            &old.state,
            &db,
            &repository,
            project,
            session,
            title,
            "",
            &answers,
            "Yes",
        )
        .expect("a question")
    };
    ask("Green or blue?");
    let posted = takeover::request_confirmation(
        &old.state,
        &old.db(),
        &DomainRepository::new(&old.db(), old.id()),
        &other,
        &here,
        &coordinators::ImportOptions::default(),
        json!({}),
    )
    .expect("a card");
    let tag = posted["confirmTag"].as_str().expect("tag").to_string();
    let asks = |on: &Computer, key: &Key| -> Vec<String> {
        let db = on.db();
        let session = DomainRepository::new(&db, on.id()).get_session(&key.0, &key.1);
        let session = session.expect("read").expect("a chat");
        let open = crate::session_needs_you::NeedsYouRecord::of(&session).open;
        open.into_iter().map(|item| item.title).collect()
    };
    assert_eq!(asks(&old, &here).len(), 2);

    let parcel = old.pack(&here, &new);
    let there = place(&new.receive(&parcel).expect("received"));
    // Until it is open there, the card is here with what it does.
    assert!(takeover::is_pending_tag(&old.db(), &here, &tag));
    let secret = old.let_go(&parcel, &there).expect("the key");
    new.open(&parcel, &secret).expect("open");
    assert_eq!(asks(&new, &key(&there)), ["Green or blue?"]);
    old.close(&parcel, &there, &[]).expect("closed");
    assert!(asks(&old, &here).is_empty());
    assert!(!takeover::has_any_pending_tag(&old.db(), &here, &tag));
}

#[path = "crew_steps_tests.rs"]
mod crew_steps;
