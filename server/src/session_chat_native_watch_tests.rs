use super::*;
use serde_json::json;

const IDLE: Duration = Duration::from_secs(21);
const LONG_IDLE: Duration = Duration::from_secs(91);

#[test]
fn a_message_an_idle_agent_never_recorded_is_lost() {
    assert!(is_lost(Some(false), Agent::Idle, IDLE));
    assert!(!is_lost(Some(false), Agent::Idle, Duration::from_secs(19)));
}

#[test]
fn a_recorded_message_or_one_the_agent_may_still_have_is_never_lost() {
    for agent in [Agent::Idle, Agent::Busy, Agent::Silent] {
        assert!(!is_lost(Some(true), agent, LONG_IDLE));
    }
    assert!(!is_lost(Some(false), Agent::Busy, LONG_IDLE));
    assert!(!is_lost(None, Agent::Busy, LONG_IDLE));
}

#[test]
fn less_is_known_so_it_waits_longer() {
    assert!(!is_lost(None, Agent::Idle, IDLE));
    assert!(is_lost(None, Agent::Idle, LONG_IDLE));
    assert!(!is_lost(Some(false), Agent::Silent, IDLE));
    assert!(is_lost(Some(false), Agent::Silent, LONG_IDLE));

    // A chat whose host died is silent, then put to sleep before it starts again: that counts anew.
    let silent_since = Instant::now().checked_sub(IDLE);
    let mut follow = Followed {
        idle_since: silent_since.map(|since| (Agent::Silent, since)),
        ..Default::default()
    };
    assert!(follow.idle_since.is_none() || follow.idle_for(Agent::Silent) >= IDLE);
    assert!(follow.idle_for(Agent::Idle) < Duration::from_secs(5));
    // One whose terminal is gone is lost, not asleep.
    let gone =
        json!({ "lifecycleState": "running", "providerState": { "lifecycleState": "missing" } });
    assert_eq!(agent_now(&gone, "P", "G"), Agent::Silent);
    let asleep =
        json!({ "lifecycleState": "sleeping", "providerState": { "lifecycleState": "missing" } });
    assert_eq!(agent_now(&asleep, "P", "G"), Agent::Idle);
}

#[test]
fn the_host_says_whether_it_still_has_the_message() {
    let idle = json!({ "working": false, "pendingPermission": null, "unrecordedMessages": 0 });
    assert_eq!(host_now(&idle), Agent::Idle);
    // A host from before this change does not count them.
    assert_eq!(host_now(&json!({ "working": false })), Agent::Idle);
    for busy in [
        json!({ "working": true, "unrecordedMessages": 0 }),
        json!({ "working": false, "unrecordedMessages": 1 }),
        json!({ "working": false, "pendingPermission": { "toolName": "Bash" } }),
        json!({}),
    ] {
        assert_eq!(host_now(&busy), Agent::Busy, "{busy}");
    }
}

#[test]
fn the_followed_messages_outlive_a_restart() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE metadata (key TEXT PRIMARY KEY, value TEXT NOT NULL, updatedAt TEXT NOT NULL)",
    )
    .unwrap();
    assert!(stored(&db).is_empty());
    let sends = vec![WatchedSend {
        id: "one".into(),
        project_id: "P1".into(),
        session_id: "S1".into(),
        text: "look at this".into(),
        delivered: Some("> quoted\nlook at this".into()),
        image_paths: vec!["/tmp/a.png".into()],
        sent_at_ms: 1_798_311_133_469,
        pause_on_recovery: false,
    }];
    store(&db, &sends).unwrap();
    assert_eq!(stored(&db), sends);
    store(&db, &[]).unwrap();
    assert!(stored(&db).is_empty());
}

#[test]
fn the_log_says_how_the_message_was_taken() {
    assert_eq!(
        accepted_words(false, &json!({ "midTurn": true })),
        "The agent took the message into its running turn."
    );
    assert_eq!(
        accepted_words(
            true,
            &json!({ "interruptedTurn": true, "restartedAgent": true, "sentAgain": 1 })
        ),
        "The message interrupted the running turn. The agent did not stop in time and was restarted. 1 earlier message(s) it had not recorded were sent again."
    );
    assert_eq!(
        accepted_words(false, &json!({})),
        "The message started a turn."
    );
}

#[tokio::test]
async fn a_lost_message_becomes_one_not_sent_row_dated_when_it_was_sent() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let db = open_gxserver_database(&paths).unwrap();
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let project = repository
        .create_project(
            json!({ "name": "Lost", "path": temp.path() })
                .as_object()
                .unwrap(),
        )
        .unwrap();
    let project_id = project["projectId"].as_str().unwrap().to_string();
    let session = repository
        .create_session(
            json!({ "projectId": project_id, "kind": "agent", "agentId": "claude",
                "cwd": temp.path(), "lifecycleState": "running" })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap();
    let send = WatchedSend {
        id: "one".into(),
        project_id: project_id.clone(),
        session_id: session["sessionId"].as_str().unwrap().to_string(),
        text: "look at this".into(),
        delivered: None,
        image_paths: Vec::new(),
        sent_at_ms: 1_798_311_133_469,
        pause_on_recovery: false,
    };
    not_sent(&state, &session, &send);
    // A second look, or a message already waiting in the queue, never adds a copy.
    not_sent(&state, &session, &send);
    let queue = crate::session_chat_queue::read_session_chat_queue_snapshot(
        &paths,
        &project_id,
        &send.session_id,
    )
    .queue;
    assert_eq!(queue.len(), 1);
    assert_eq!(queue[0].text, "look at this");
    assert_eq!(queue[0].state, "failed");
    assert_eq!(queue[0].error_message.as_deref(), Some(NOT_RECORDED));
    assert_eq!(queue[0].created_at, "2026-12-26T18:52:13.469Z");
}

/// The chat's host died while its agent compacted, with three messages and a queued one waiting.
#[tokio::test]
async fn what_a_dead_host_held_goes_out_again_first_and_in_order() {
    let temp = tempfile::tempdir().unwrap();
    let paths = crate::paths::get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = crate::server::tests::helpers::test_app_state(paths.clone());
    let db = open_gxserver_database(&paths).unwrap();
    let repository = DomainRepository::new(&db, &state.metadata.server_id);
    let project = repository
        .create_project(
            json!({ "name": "Held", "path": temp.path() })
                .as_object()
                .unwrap(),
        )
        .unwrap();
    let project_id = project["projectId"].as_str().unwrap().to_string();
    let chat = || {
        repository
            .create_session(
                json!({ "projectId": project_id, "kind": "agent", "agentId": "claude",
                    "cwd": temp.path(), "lifecycleState": "running" })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap()
    };
    let follow = |session: &Value, texts: &[&str]| {
        change(&state, |sends| {
            sends.extend(texts.iter().map(|text| WatchedSend {
                id: uuid::Uuid::new_v4().to_string(),
                project_id: project_id.clone(),
                session_id: session["sessionId"].as_str().unwrap().to_string(),
                text: text.to_string(),
                delivered: None,
                image_paths: Vec::new(),
                sent_at_ms: chrono::Utc::now().timestamp_millis(),
                pause_on_recovery: false,
            }))
        });
    };
    let queue = |session: &Value| {
        let id = session["sessionId"].as_str().unwrap();
        crate::session_chat_queue::read_session_chat_queue_snapshot(&paths, &project_id, id).queue
    };
    let texts = |session: &Value| {
        queue(session)
            .into_iter()
            .map(|row| row.text)
            .collect::<Vec<_>>()
    };
    let session = chat();
    let id = session["sessionId"].as_str().unwrap();
    let paths_of = Some(&paths);
    crate::session_chat_queue::append_prompt(
        paths_of,
        &db,
        &project_id,
        id,
        "queued",
        false,
        &[],
        None,
        None,
    )
    .unwrap();
    let held = ["the page's answers", "second", "second"];
    follow(&session, &held);

    // Not while the host may still have them.
    assert!(!bring_back(&state, &session, || false));
    assert_eq!(texts(&session), ["queued"]);

    assert!(bring_back(&state, &session, || true));
    let expected = ["the page's answers", "second", "second", "queued"];
    assert_eq!(texts(&session), expected);
    assert!((queue(&session).iter()).all(|row| row.state == "queued" && !row.paused));
    // Once: neither the next start nor the look at lost messages brings them again.
    assert!(bring_back(&state, &session, || true));
    assert_eq!(texts(&session), expected);
    assert!(!watched()
        .lock()
        .unwrap()
        .iter()
        .any(|send| send.session_id == id));

    // After a Stop they wait for the user.
    let mut stopped = chat();
    stopped["runtimeSettings"]["agentActivity"]["userInterrupted"] = json!(true);
    follow(&stopped, &["third"]);
    assert!(bring_back(&state, &stopped, || true));
    assert!(queue(&stopped).iter().all(|row| row.paused));
    assert_eq!(texts(&stopped), ["third"]);

    // Every start asks by itself; a sleep and a chat that stays closed don't.
    let other = chat();
    follow(&other, &["fourth"]);
    let start = |session: &Value, path: &str, unless_closed: bool| {
        let params = json!({ "projectId": project_id, "sessionId": session["sessionId"],
            "unlessClosed": unless_closed });
        before_start(&state, path, params.as_object().unwrap());
    };
    start(&other, "/api/sleepSession", false);
    let closed = json!({ "projectId": project_id, "sessionId": other["sessionId"],
        "lifecycleState": "stopped" });
    repository
        .update_session_for_lifecycle(closed.as_object().unwrap())
        .unwrap();
    start(&other, "/api/wakeSession", true);
    assert!(texts(&other).is_empty());
    start(&other, "/api/wakeSession", false);
    assert_eq!(texts(&other), ["fourth"]);
}
