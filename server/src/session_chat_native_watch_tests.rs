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
    }];
    store(&db, &sends);
    assert_eq!(stored(&db), sends);
    store(&db, &[]);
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
