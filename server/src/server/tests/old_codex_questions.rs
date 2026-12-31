//! A question Codex asked, in a chat that changed its agent since (GitHub #3598): never open, always
//! skippable, and an answer to it is refused in plain words. The question of the Codex that has the
//! chat now stays: losing that one would be worse than the old card.

use super::*;
use crate::session_chat_async_questions::{
    async_questions_since, dismiss, pending_question_count, publish_pending, retired_question_ids,
};

const ASKED_AT: i64 = 1_798_500_000_000;
const CODEX_STARTED: &str = "2026-12-28T10:00:00.000Z";

fn chat(agent: &str, runtime: Value) -> (tempfile::TempDir, Arc<AppState>, String, String) {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state_for(get_gxserver_paths(Some(temp.path().to_path_buf())), "S1q");
    let db = open_gxserver_database(&state.paths).expect("db");
    let repository = DomainRepository::new(&db, "S1q");
    let project = repository
        .create_project(
            json!({ "name": "App", "path": temp.path() })
                .as_object()
                .expect("params"),
        )
        .expect("project");
    let project_id = project["projectId"].as_str().expect("id").to_string();
    let mut settings = json!({ "agentName": agent, "agentSessionId": "talk-1" });
    settings
        .as_object_mut()
        .expect("settings")
        .extend(runtime.as_object().expect("runtime").clone());
    let session = repository
        .create_session(
            json!({ "projectId": project_id, "kind": "agent", "agentId": agent,
                "title": "Pick a theme", "runtimeSettings": settings })
            .as_object()
            .expect("params"),
            false,
        )
        .expect("session");
    let session_id = session["sessionId"].as_str().expect("id").to_string();
    (temp, state, project_id, session_id)
}

fn stored(state: &AppState, project: &str, session: &str) -> Value {
    let db = open_gxserver_database(&state.paths).expect("db");
    DomainRepository::new(&db, "S1q")
        .get_session(project, session)
        .expect("read")
        .expect("session")
}

async fn press(state: &AppState, project: &str, session: &str, mut press: Value) -> Option<String> {
    press["projectId"] = json!(project);
    press["sessionId"] = json!(session);
    let user = crate::security::Principal::Owner {
        device_id: "desk".to_string(),
    };
    let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
        state,
        Some(&user),
        "/api/answerSessionChatPrompt".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &json!({ "params": press }),
    )
    .await;
    if routed.response.status().is_success() {
        return None;
    }
    assert_eq!(routed.response.status(), StatusCode::CONFLICT);
    let envelope = response_json(routed.response).await;
    Some(envelope["message"].as_str().expect("message").to_string())
}

#[tokio::test(flavor = "multi_thread")]
async fn another_agents_chat_closes_codexs_old_question_and_refuses_its_answer() {
    for agent in ["antigravity", "claude", "opencode"] {
        // The ids an older Ghostex could leave behind on the row.
        let (_temp, state, project, session) = chat(
            agent,
            json!({
                "sessionChatAsyncQuestionIds": ["q:0"],
                "joinedChat": { "history": "/h.jsonl", "since": ASKED_AT + 60_000,
                    "lastAgentId": "codex", "divider": "fork-boundary:switched:claude:1" },
            }),
        );
        let row = stored(&state, &project, &session);
        assert_eq!(pending_question_count(&row), 0, "{agent} asks nothing");
        assert!(async_questions_since(&row).is_some_and(|since| since > ASKED_AT));

        let answer = json!({ "kind": "asyncQuestion", "questionId": "q:0", "text": "Dark" });
        let refusal = press(&state, &project, &session, answer)
            .await
            .expect("Codex can't get it");
        assert!(refusal.contains("your answer was not sent"), "{refusal}");
        assert!(retired_question_ids(&stored(&state, &project, &session)).is_empty());

        let skip = json!({ "kind": "dismissAsyncQuestion", "questionId": "q:0" });
        assert_eq!(press(&state, &project, &session, skip).await, None);
        assert_eq!(
            retired_question_ids(&stored(&state, &project, &session)),
            ["q:0"]
        );
    }
}

/// Codex isn't running here, so nothing can be closed in its terminal.
#[tokio::test(flavor = "multi_thread")]
async fn skip_closes_a_codex_card_its_terminal_can_not_close() {
    let (_temp, state, project, session) = chat(
        "codex",
        json!({ "sessionChatAsyncQuestionIds": ["q:0", "r:0"] }),
    );
    let skip = json!({ "kind": "dismissAsyncQuestion", "questionId": "q:0" });
    assert_eq!(press(&state, &project, &session, skip).await, None);
    let row = stored(&state, &project, &session);
    assert_eq!(retired_question_ids(&row), ["q:0"]);
    assert_eq!(pending_question_count(&row), 1, "the other one still waits");
}

#[test]
fn the_running_codexs_questions_stay_open() {
    let (_temp, state, project, session) = chat(
        "codex",
        json!({
            "sessionChatCodexStartedAt": CODEX_STARTED,
            "sessionChatAsyncQuestionIds": ["q:0"],
        }),
    );
    let row = stored(&state, &project, &session);
    let started = chrono::DateTime::parse_from_rfc3339(CODEX_STARTED)
        .expect("time")
        .timestamp_millis();
    assert_eq!(async_questions_since(&row), Some(started));
    assert_eq!(pending_question_count(&row), 1);
    // A report read before the chat changed its conversation says nothing about the new one.
    let mut before = row.clone();
    before["runtimeSettings"]["agentSessionId"] = json!("talk-0");
    publish_pending(&state, &before, &project, &session, &["old:0"]).expect("publish");
    assert_eq!(
        pending_question_count(&stored(&state, &project, &session)),
        1
    );
    let ids = "/runtimeSettings/sessionChatAsyncQuestionIds";
    assert_eq!(
        stored(&state, &project, &session).pointer(ids),
        Some(&json!(["q:0"]))
    );
    publish_pending(&state, &row, &project, &session, &["q:0", "r:0"]).expect("publish");
    let row = stored(&state, &project, &session);
    assert_eq!(pending_question_count(&row), 2);
    dismiss(&state, &project, &session, "r:0").expect("dismiss");
    assert_eq!(
        pending_question_count(&stored(&state, &project, &session)),
        1
    );
}

/// A sleeping chat that never left Codex keeps its card, also in another project.
#[test]
fn a_chat_that_never_left_codex_keeps_its_card() {
    for joined in [
        Value::Null,
        json!({ "history": "/h.jsonl", "since": ASKED_AT + 60_000, "lastAgentId": "codex",
            "divider": "fork-boundary:moved:folder:1" }),
        json!({ "history": "/h.jsonl", "since": ASKED_AT + 60_000, "lastAgentId": "codex" }),
    ] {
        let (_temp, state, project, session) = chat("codex", json!({}));
        let mut row = stored(&state, &project, &session);
        row["lifecycleState"] = json!("sleeping");
        row["runtimeSettings"]["joinedChat"] = joined;
        assert_eq!(async_questions_since(&row), None);
    }
}

#[test]
fn codex_back_in_its_chat_keeps_only_questions_after_the_line() {
    let since = ASKED_AT + 60_000;
    let (_temp, state, project, session) = chat(
        "codex",
        json!({
            // Its first run's start, which came back with its settings.
            "sessionChatCodexStartedAt": "2020-01-01T00:00:00.000Z",
            "joinedChat": { "history": "/h.jsonl", "since": since, "lastAgentId": "claude",
                "divider": "fork-boundary:switched:codex:1",
                "start": { "path": "/rollout.jsonl", "offset": 900 } },
        }),
    );
    let row = stored(&state, &project, &session);
    // The chat's rows after the line start at `since + 1` (`settle_after`).
    assert_eq!(async_questions_since(&row), Some(since + 1));
    let start = |path: &str| {
        crate::session_chat_async_questions::part_start(&row, std::path::Path::new(path))
    };
    assert_eq!(start("/rollout.jsonl"), 900);
    assert_eq!(start("/another.jsonl"), 0);
}
