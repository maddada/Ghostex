//! What the user answers in the Inbox reaches the agent that asked while that agent still works:
//! once, in order, ahead of what waits for the turn's end, and never into an open approval.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::{all_taken, nothing_taken};
use super::*;
use crate::session_chat_queue::enqueue_session_chat_prompt;
use crate::session_needs_you::{add_for_thread_with, coordinator_of, NewItem, ThreadAskOptions};

/// A coordinator's thread in the middle of a turn, with its coordinator in the same project.
struct Worker {
    chat: Chat,
    coordinator: String,
}

impl Worker {
    fn new(agent: &'static str) -> Self {
        let chat = Chat::new(agent, json!({}));
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let coordinator = DomainRepository::new(&db, chat.state.metadata.server_id.as_str())
            .create_session(
                json!({ "projectId": chat.project, "kind": "agent", "agentId": "claude",
                    "title": "Coordinator", "lifecycleState": "running" })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        db.execute(
            "INSERT INTO coordinators (projectId, sessionId, createdAt, updatedAt) VALUES (?1, ?2, 'x', 'x')",
            [&chat.project, &coordinator],
        )
        .unwrap();
        crate::coordinators::link_thread(
            &db,
            &chat.project,
            &chat.session,
            &chat.project,
            &coordinator,
            "task",
        )
        .unwrap();
        chat.works();
        Self { chat, coordinator }
    }

    fn key(&self) -> crate::coordinators::SessionKey {
        (self.chat.project.clone(), self.chat.session.clone())
    }

    /// The thread's own `ghostex needs-you add`: the question's tag and its item.
    fn asks(&self, title: &str) -> (String, String) {
        let db = open_gxserver_database(&self.chat.state.paths).unwrap();
        let repository = DomainRepository::new(&db, self.chat.state.metadata.server_id.as_str());
        let item = NewItem {
            title: title.to_string(),
            answers: vec!["Yes".to_string(), "No".to_string()],
            ..NewItem::default()
        };
        let added = add_for_thread_with(
            &db,
            &repository,
            &coordinator_of(&db, &self.key()).unwrap(),
            item.checked().unwrap(),
            ThreadAskOptions::default(),
        )
        .unwrap();
        let text = |key: &str| added[key].as_str().unwrap().to_string();
        (text("tag"), text("item"))
    }

    /// The user's click on the card in the Inbox.
    async fn answered(&self, (tag, item): &(String, String), answer: &str) -> (StatusCode, Value) {
        let routed = route_http(
            self.chat.state.clone(),
            rpc_request(
                "/api/coordinatorBoard",
                &self.chat.state.auth_token,
                json!({ "params": { "op": "answer", "projectId": self.chat.project,
                    "sessionId": self.coordinator, "item": item, "ask": tag, "answer": answer } }),
            ),
            format!("answer-{tag}"),
        )
        .await;
        let status = routed.response.status();
        (status, response_json(routed.response).await)
    }

    async fn takes_answer(&self, ask: &(String, String), answer: &str) {
        let (status, body) = self.answered(ask, answer).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["result"]["forwardedToThread"], true, "{body}");
    }

    fn waits_for_the_next_stop(&self, text: &str) {
        let db = open_gxserver_database(&self.chat.state.paths).unwrap();
        enqueue_session_chat_prompt(&db, &self.chat.project, &self.chat.session, text, false)
            .unwrap();
    }

    fn still_waiting(&self) -> Vec<String> {
        (self.chat.waiting().into_iter().map(|row| row.text)).collect()
    }
}

/// GitHub #3611: answers waited for the end of the turn, up to 2 hours and 24 minutes.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_reaches_the_agent_in_the_middle_of_its_turn() {
    for agent in ["claude", "codex"] {
        let worker = Worker::new(agent);
        let host = Host::open_mid_turn(&worker.chat);
        let _queue = worker.chat.runs_queue();
        let ask = worker.asks("Commit the parser?");
        worker.takes_answer(&ask, "Yes").await;
        all_taken(&host, &[&format!("{}: Yes", ask.0)]).await;
        assert!(worker.still_waiting().is_empty(), "{agent}");
    }
}

/// What waits for the turn's end stays where it is, and the answers keep the user's order.
#[tokio::test(flavor = "multi_thread")]
async fn answers_pass_what_waits_for_the_end_of_the_turn() {
    let worker = Worker::new("claude");
    let host = Host::open_mid_turn(&worker.chat);
    worker.waits_for_the_next_stop("Then write the changelog");
    let (first, second) = (worker.asks("Commit it?"), worker.asks("Push it?"));
    worker.takes_answer(&second, "No").await;
    worker.takes_answer(&first, "Yes").await;
    let _queue = worker.chat.runs_queue();
    let (no, yes) = (format!("{}: No", second.0), format!("{}: Yes", first.0));
    all_taken(&host, &[&no, &yes]).await;
    assert_eq!(worker.still_waiting(), ["Then write the changelog"]);
    worker
        .chat
        .set("agentActivity", json!({ "activity": "idle" }));
    all_taken(&host, &[&no, &yes, "Then write the changelog"]).await;
    assert!(worker.still_waiting().is_empty());
}

/// An answer on a Live page that has to wait for the input box waits with the Inbox answers, in the
/// order they were given, and not behind what is queued for the end of the turn.
#[tokio::test(flavor = "multi_thread")]
async fn held_page_and_inbox_answers_keep_their_order() {
    let worker = Worker::new("claude");
    worker.waits_for_the_next_stop("Then write the changelog");
    let (first, last) = (worker.asks("Commit it?"), worker.asks("Push it?"));
    let page =
        "<ghostex-page-answers page=\"p1\" title=\"Colours\">\nQ9: Blue\n</ghostex-page-answers>";
    worker.takes_answer(&first, "Yes").await;
    crate::server::queue_session_chat_prompt(
        &worker.chat.state,
        &worker.chat.project,
        &worker.chat.session,
        page,
        true,
    )
    .unwrap();
    worker.takes_answer(&last, "No").await;
    let (yes, no) = (format!("{}: Yes", first.0), format!("{}: No", last.0));
    assert_eq!(
        worker.still_waiting(),
        [yes.as_str(), page, &no, "Then write the changelog"]
    );
}

/// An answer typed into an open approval would decide it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_waits_for_an_open_approval() {
    let worker = Worker::new("claude");
    let host = Host::open_mid_turn(&worker.chat);
    let ask = worker.asks("Commit it?");
    let card = json!({ "kind": "approval", "tool": "Bash", "summary": "rm -rf build" });
    *host.asks.lock().unwrap() = card.clone();
    worker.chat.set(
        "agentActivity",
        json!({ "activity": "attention", "sessionChatPrompt": card.to_string() }),
    );
    let _queue = worker.chat.runs_queue();
    worker.takes_answer(&ask, "Yes").await;
    nothing_taken(&host).await;
    *host.asks.lock().unwrap() = Value::Null;
    worker.chat.works();
    all_taken(&host, &[&format!("{}: Yes", ask.0)]).await;
}

/// gxserver stopped after the user answered and before the agent had it.
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_goes_in_once_after_a_restart() {
    let worker = Worker::new("codex");
    let ask = worker.asks("Commit it?");
    worker.takes_answer(&ask, "Yes").await;
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&worker.chat.state.paths)
        .unwrap();
    let host = Host::open_mid_turn(&worker.chat);
    let _queue = worker.chat.runs_queue();
    all_taken(&host, &[&format!("{}: Yes", ask.0)]).await;
}

/// The thread's queue refused the answer, so nobody is told the thread has it: the app then sends it
/// to the coordinator (gx-chat-core coordinator_board/answers.rs `message_follows`).
#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_could_not_be_queued_is_not_called_forwarded() {
    let worker = Worker::new("claude");
    let ask = worker.asks("Commit it?");
    let db = open_gxserver_database(&worker.chat.state.paths).unwrap();
    db.execute_batch(
        "CREATE TRIGGER no_messages BEFORE INSERT ON session_chat_queued_prompts \
         BEGIN SELECT RAISE(ABORT, 'database is locked'); END;",
    )
    .unwrap();
    let (status, body) = worker.answered(&ask, "Yes").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["result"]["forwardedToThread"].is_null(), "{body}");
}
