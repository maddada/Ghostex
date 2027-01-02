//! Messages for a chat at its usage limit wait in its queue: in order, once each, never against
//! Stop, and never because a limit was misread.
use super::limit_carry_on::{Chat, Host, LIMIT};
use super::*;
use crate::session_chat_queue_runtime as queue;
use std::time::Duration;

/// Long enough for the queue (one look a second) to have sent whatever it would send.
const SETTLED: Duration = Duration::from_secs(4);

impl Chat {
    /// A chat that waits for its own account's limit to reset, so no account is ever switched.
    pub(super) fn waiting_for_reset() -> Self {
        Self::new(
            "claude",
            json!({ "accountPolicyOverride": { "enabled": true, "atLimit": "wait",
                "priority": "soonestReset", "retryErrors": true } }),
        )
    }

    /// The account refused the agent's last call: its conversation and its card say so.
    pub(super) fn hits_limit(&self) {
        self.write_row(
            json!({ "type": "assistant", "isApiErrorMessage": true, "message": {
            "role": "assistant", "model": "<synthetic>",
            "content": [{ "type": "text", "text": LIMIT.as_str() }],
        } }),
        );
        self.shows_limit();
    }

    fn shows_limit(&self) {
        self.limit(&chrono::Utc::now().to_rfc3339());
    }

    pub(super) fn set(&self, field: &str, value: Value) {
        let db = open_gxserver_database(&self.state.paths).unwrap();
        let repo = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let row = self.stored();
        let mut runtime = row["runtimeSettings"].as_object().unwrap().clone();
        runtime.insert(field.into(), value);
        crate::accounts::endpoint::update_session_members(&repo, &row, &runtime, &[field]).unwrap();
    }

    pub(super) fn works(&self) {
        let started = (chrono::Utc::now() + chrono::Duration::seconds(1)).to_rfc3339();
        self.set(
            "agentActivity",
            json!({ "activity": "working", "workingSource": "explicit",
                "lastChangedAt": started, "updatedAt": started }),
        );
    }

    /// What a switch leaves behind: the old login's limit is over.
    pub(super) fn moves(&self) {
        self.set(
            "accountSuppressedUsageNoticeAt",
            json!(chrono::Utc::now().to_rfc3339()),
        );
        self.set("accountRecovery", Value::Null);
        self.state.session_chat_option_cache.lock().unwrap().clear();
    }

    /// The user writes in the chat box.
    pub(super) async fn write(&self, text: &str) -> Value {
        crate::session_chat_send::sender_mark::note_user_send(
            &self.state.paths,
            &self.project,
            &self.session,
            text,
        );
        self.agent_writes(text).await
    }

    /// Another agent writes to the chat.
    pub(super) async fn agent_writes(&self, text: &str) -> Value {
        self.send(text, false).await
    }

    async fn send(&self, text: &str, interrupt: bool) -> Value {
        let body = json!({ "params": { "projectId": self.project, "sessionId": self.session,
            "text": text, "interrupt": interrupt } });
        let routed = crate::session_chat_send::handle_send_session_chat_message_http(
            &self.state,
            "/api/sendSessionChatMessage".to_string(),
            "r1".to_string(),
            &body,
        )
        .await;
        response_json(routed.response).await["result"].clone()
    }

    async fn write_and_wait(&self, text: &str) {
        let answer = self.write(text).await;
        assert_eq!(answer["queuedReason"], "waitingForAccount", "{answer}");
    }

    pub(super) fn waiting(&self) -> Vec<crate::session_chat_queue::SessionChatQueuedPrompt> {
        let db = open_gxserver_database(&self.state.paths).unwrap();
        crate::session_chat_queue::read_session_chat_queue_snapshot_with(
            &db,
            &self.project,
            &self.session,
        )
        .queue
    }

    /// What the first waiting message shows. The words are kept per process, so the queue of another
    /// test running at the same time clears them until this one's next look.
    async fn first_shows(&self, label: &str) {
        self.until(label, |chat| {
            chat.waiting()
                .first()
                .is_some_and(|row| row.wait_label.as_deref() == Some(label))
        })
        .await;
    }

    /// The queue as the server runs it.
    pub(super) fn runs_queue(&self) -> tokio::sync::broadcast::Sender<()> {
        let (stop, stopped) = tokio::sync::broadcast::channel(1);
        queue::SessionChatQueueRuntime::new(
            self.state.paths.clone(),
            self.state.metadata.server_id.clone(),
            queue::session_chat_queue_sender_factory(&self.state),
            crate::session_chat_model_selection::sender(&self.state),
            queue::session_chat_queue_publisher_factory(&self.state),
            queue::session_chat_queue_notice_reader(&self.state),
            queue::session_chat_queue_limit_reader(&self.state),
            queue::session_chat_queue_composer_reader(&self.state),
            queue::session_chat_queue_compacting_refresher(&self.state),
            queue::session_chat_queue_waker(&self.state),
            queue::session_chat_queue_stuck_notifier(&self.state),
            queue::session_chat_queue_input_box_reloader(&self.state),
        )
        .start(stopped);
        stop
    }
}

pub(super) async fn all_taken(host: &Host, expected: &[&str]) {
    // Each message takes about eight seconds, longer on a busy computer.
    for _ in 0..600 {
        if host.taken().len() >= expected.len() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Nothing goes in twice either.
    tokio::time::sleep(SETTLED).await;
    assert_eq!(host.taken(), expected);
}

pub(super) async fn nothing_taken(host: &Host) {
    tokio::time::sleep(SETTLED).await;
    assert!(host.taken().is_empty(), "{:?}", host.taken());
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_wait_in_order_and_go_in_once_the_chat_moved() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    chat.hits_limit();
    for text in ["first", "second", "third"] {
        chat.write_and_wait(text).await;
    }
    nothing_taken(&host).await;
    assert_eq!(chat.waiting().len(), 3);
    chat.first_shows("Waiting for an account").await;
    chat.moves();
    all_taken(&host, &["first", "second", "third"]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_misread_limit_holds_nothing() {
    // Words on the screen that the conversation knows nothing of.
    let misread = Chat::waiting_for_reset();
    misread.answers();
    misread.shows_limit();
    // A limit the agent answered after.
    let over = Chat::waiting_for_reset();
    over.hits_limit();
    over.answers();
    // A turn that started after the limit and still runs.
    let working = Chat::waiting_for_reset();
    working.hits_limit();
    working.works();
    // Ghostex told it to go on after the limit's reset.
    let resumed = Chat::waiting_for_reset();
    resumed.hits_limit();
    let started = (chrono::Utc::now() + chrono::Duration::seconds(1)).to_rfc3339();
    resumed.set(
        "accountRecovery",
        json!({ "status": "resumed", "trigger": "usageLimit", "updatedAt": started }),
    );
    for (case, chat) in [
        ("misread", misread),
        ("over", over),
        ("working", working),
        ("resumed", resumed),
    ] {
        let host = Host::open(&chat, None);
        tokio::time::sleep(Duration::from_millis(300)).await;
        let answer = chat.write("hello").await;
        assert!(answer["queuedReason"].is_null(), "{case}: {answer}");
        assert_eq!(host.taken(), ["hello"], "{case}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_nothing_would_continue_and_a_login_command_hold_nothing() {
    let off = Chat::new(
        "claude",
        json!({ "accountPolicyOverride": { "enabled": false, "atLimit": "wait",
            "priority": "soonestReset", "retryErrors": true } }),
    );
    off.hits_limit();
    let hold = |chat: &Chat, text: &str| {
        crate::accounts::limit_hold::holds_message(&chat.state, &chat.stored(), text)
    };
    assert!(!hold(&off, "hello"));
    let chat = Chat::waiting_for_reset();
    chat.hits_limit();
    assert!(hold(&chat, "hello"));
    assert!(hold(&chat, "/compact"));
    for command in ["/login", "/usage", "/model opus"] {
        assert!(!hold(&chat, command), "{command}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn send_now_gets_a_waiting_message_in_at_the_limit() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    chat.hits_limit();
    chat.write_and_wait("first").await;
    chat.write_and_wait("second").await;
    nothing_taken(&host).await;
    let params = json!({ "projectId": chat.project, "sessionId": chat.session,
        "promptId": chat.waiting()[1].id });
    let routed = queue::handle_send_session_chat_queued_prompt_http(
        &chat.state,
        "/api/sendSessionChatQueuedPrompt".to_string(),
        "r1".to_string(),
        params.as_object().unwrap(),
    )
    .await;
    let answer = response_json(routed.response).await;
    assert_eq!(answer["result"]["sent"], true, "{answer}");
    all_taken(&host, &["second"]).await;
    assert_eq!(chat.waiting().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_ends_the_wait_for_the_messages_behind_it() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    chat.hits_limit();
    chat.write_and_wait("first").await;
    chat.write_and_wait("second").await;
    chat.set(
        "accountRecovery",
        json!({ "status": "waiting", "trigger": "usageLimit",
            "noticeDetectedAt": chrono::Utc::now().to_rfc3339() }),
    );
    nothing_taken(&host).await;
    // A message sent anyway got an answer, and the card is gone.
    chat.state.session_chat_option_cache.lock().unwrap().clear();
    chat.answers();
    all_taken(&host, &["first", "second"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_keeps_waiting_messages_until_the_user_writes_again() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    chat.hits_limit();
    chat.write_and_wait("first").await;
    chat.user_action(true);
    nothing_taken(&host).await;
    // Not even when the card is gone, a new server has not read the screen yet, or time passes.
    chat.state.session_chat_option_cache.lock().unwrap().clear();
    nothing_taken(&host).await;
    chat.first_shows("Stopped").await;
    assert_eq!(chat.waiting()[0].state, "queued");
    // Another agent's message is no reason to go on.
    let report = chat.agent_writes("report").await;
    assert_eq!(report["queuedReason"], "waitingForAccount", "{report}");
    assert_eq!(chat.runtime("/accountRecoverySuppressed"), true);
    chat.write_and_wait("second").await;
    assert_eq!(chat.runtime("/accountRecoverySuppressed"), false);
    chat.moves();
    all_taken(&host, &["first", "report", "second"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_loses_no_waiting_message_and_sends_none_twice() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let queue = chat.runs_queue();
    chat.hits_limit();
    chat.write_and_wait("first").await;
    chat.write_and_wait("second").await;
    let _ = queue.send(());
    tokio::time::sleep(Duration::from_millis(1500)).await;
    // The new server knows nothing of the screen, and its card asks for Continue.
    chat.state.session_chat_option_cache.lock().unwrap().clear();
    chat.set(
        "accountRecovery",
        json!({ "status": "paused", "trigger": "usageLimit" }),
    );
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    let _queue = chat.runs_queue();
    nothing_taken(&host).await;
    assert_eq!(chat.waiting().len(), 2);
    chat.first_shows("Waiting for Continue").await;
    chat.moves();
    all_taken(&host, &["first", "second"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_turn_that_only_started_frees_no_waiting_message() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    chat.hits_limit();
    chat.write_and_wait("first").await;
    // Something was sent anyway: the agent works, until the account refuses it again.
    chat.works();
    nothing_taken(&host).await;
    chat.set("agentActivity", json!({ "activity": "idle" }));
    chat.hits_limit();
    nothing_taken(&host).await;
    chat.moves();
    all_taken(&host, &["first"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interrupt_and_send_stops_no_waiting_message() {
    let chat = Chat::waiting_for_reset();
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    chat.hits_limit();
    chat.write_and_wait("first").await;
    chat.send("now", true).await;
    all_taken(&host, &["now"]).await;
    assert_eq!(chat.runtime("/accountRecoverySuppressed"), false);
    chat.first_shows("Waiting for an account").await;
    chat.moves();
    all_taken(&host, &["now", "first"]).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn writing_ends_stop_whatever_else_the_message_waits_for() {
    // `atLimit` off: nothing moves the chat, so its messages are not held, but Stop still is.
    for policy in [true, false] {
        let chat = Chat::new(
            "claude",
            json!({ "accountPolicyOverride": { "enabled": policy, "atLimit": "wait",
                "priority": "soonestReset", "retryErrors": true } }),
        );
        chat.hits_limit();
        chat.user_action(true);
        let sends = |text: &'static str| {
            let (state, row) = (chat.state.clone(), chat.stored());
            async move { crate::accounts::limit_hold::hold_sent(&state, &row, text).await }
        };
        assert_eq!(sends("report").await, policy);
        assert_eq!(chat.runtime("/accountRecoverySuppressed"), true);
        crate::session_chat_send::sender_mark::note_user_send(
            &chat.state.paths,
            &chat.project,
            &chat.session,
            "go on",
        );
        assert_eq!(sends("go on").await, policy);
        assert_eq!(chat.runtime("/accountRecoverySuppressed"), false);
    }
}
