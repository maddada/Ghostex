//! A message a Native chat accepted and the agent never recorded always ends as a Not sent row
//! with Retry, exactly one, and a Retry sends it once (CDXC:SessionChat 2026-12-26 in
//! `session/unrecorded.rs`).

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome, StorageKey, TranscriptItem,
    UserAction,
};
use ghostex_gx_protocol::ChatStatus;
use serde_json::{json, Value};

struct Host {
    core: ChatCore,
    now_ms: f64,
    turn: u128,
    /// The `sendRequestId` of every message handed to gxserver.
    sent: Vec<String>,
}

impl Host {
    fn native() -> Self {
        let mut core = ChatCore::new();
        let state = core.state_mut();
        state.session.agent = Some("claude".into());
        state.session.non_cli_mode = Some(true);
        state.session.server_status = ChatStatus::Ready;
        state.session.queue_prompts = Some(Vec::new()).into();
        state.core.controller_started = true;
        Self {
            core,
            now_ms: 1_798_311_133_000.0,
            turn: 0,
            sent: Vec::new(),
        }
    }

    fn context(&mut self) -> ChatContext {
        self.turn += 1;
        ChatContext {
            now_ms: self.now_ms,
            ..Default::default()
        }
        .with_random_ids([0x1000 + self.turn, 0x2000 + self.turn])
    }

    fn drive(&mut self, event: Event) {
        let context = self.context();
        let mut effects = self.core.handle(event, context);
        while !effects.is_empty() {
            let mut next = Vec::new();
            for effect in std::mem::take(&mut effects) {
                let answer = match effect {
                    Effect::WriteStorage { key, .. } => Event::StorageWritten { key, error: None },
                    Effect::FlushStorage { store } => Event::StorageWritten {
                        key: StorageKey {
                            store,
                            suffix: String::new(),
                        },
                        error: None,
                    },
                    Effect::SendRpc {
                        request_id,
                        method,
                        params,
                    } => {
                        if matches!(method, ChatRpcMethod::SendSessionChatMessage) {
                            self.sent
                                .push(params["sendRequestId"].as_str().unwrap_or("").to_string());
                        }
                        Event::RpcSettled {
                            request_id,
                            outcome: Box::new(RpcOutcome::Ok { result: json!({}) }),
                        }
                    }
                    _ => continue,
                };
                let context = self.context();
                next.extend(self.core.handle(answer, context));
            }
            effects = next;
        }
    }

    fn act(&mut self, action: Value) {
        let action: UserAction = serde_json::from_value(action).expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    fn send(&mut self, text: &str) {
        self.act(
            json!({ "type": "send", "text": text, "sendRequestId": format!("id-{text}"),
            "draftVersion": { "draftId": format!("draft-{text}"), "revision": 1 } }),
        );
    }

    /// Time passes, a second at a time, as a host's timers fire.
    fn wait(&mut self, seconds: u32) {
        for _ in 0..seconds {
            self.now_ms += 1_000.0;
            self.drive(Event::Tick);
        }
    }

    fn working(&mut self) -> bool {
        ghostex_gx_chat_core::session::working::is_working(self.core.state())
    }

    /// The user's rows: (text, delivery state, promptId).
    fn rows(&mut self) -> Vec<(String, String, String)> {
        let context = self.context();
        ghostex_gx_chat_core::transcript::rows::rows(self.core.state(), &context)
            .into_iter()
            .filter_map(|item| match item {
                TranscriptItem::Message { message } => {
                    Some(serde_json::to_value(&message).unwrap())
                }
                _ => None,
            })
            .filter(|row| row["role"] == "user")
            .map(|row| {
                let words = |key: &str| {
                    row["startupDelivery"][key]
                        .as_str()
                        .unwrap_or("")
                        .to_string()
                };
                (
                    row["text"]
                        .as_str()
                        .or(row["markdown"].as_str())
                        .unwrap_or_default()
                        .to_string(),
                    words("state"),
                    words("promptId"),
                )
            })
            .collect()
    }

    fn queue(&mut self, rows: Value) {
        self.core.state_mut().session.queue_prompts = Some(rows.as_array().unwrap().clone()).into();
    }
}

#[test]
fn a_message_an_idle_agent_never_recorded_stops_counting_as_work_and_offers_retry() {
    let mut host = Host::native();
    host.send("hello");
    assert!(host.working());
    host.wait(44);
    assert!(host.working());
    host.wait(3);
    assert!(!host.working());
    let rows = host.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1, "failed");
    host.act(json!({ "type": "retryQueue", "promptId": rows[0].2 }));
    // Once more, under an id gxserver has not delivered yet, and as the same row.
    assert_eq!(host.sent.len(), 2);
    assert_ne!(host.sent[0], host.sent[1]);
    assert_eq!(host.rows().len(), 1);
    assert_eq!(host.rows()[0].1, "");
    host.wait(20);
    assert_eq!(host.sent.len(), 2);
}

#[test]
fn a_message_is_left_alone_while_the_agent_works() {
    let mut host = Host::native();
    host.core.state_mut().session.server_working = true;
    host.send("hello");
    host.wait(120);
    assert_eq!(host.rows()[0].1, "");
    host.core.state_mut().session.server_working = false;
    host.wait(44);
    assert_eq!(host.rows()[0].1, "");
    host.wait(3);
    assert_eq!(host.rows()[0].1, "failed");
}

#[test]
fn gxserver_s_not_sent_row_takes_the_message_over() {
    let mut host = Host::native();
    host.send("hello");
    let failed = json!([{ "id": "row-1", "text": "hello", "startupSend": true, "state": "failed",
        "errorMessage": "The agent stopped before it got to this message.",
        "createdAt": "2026-12-26T18:52:13.000Z" }]);
    host.wait(20);
    host.queue(failed.clone());
    host.wait(60);
    let rows = host.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(
        (rows[0].1.as_str(), rows[0].2.as_str()),
        ("failed", "row-1")
    );

    // And so when it comes after the chat's own rule.
    let mut late = Host::native();
    late.send("hello");
    late.wait(50);
    late.queue(failed);
    late.wait(1);
    let rows = late.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].2, "row-1");
}

#[test]
fn remove_and_edit_take_the_row_away_without_sending() {
    for (action, extra) in [
        ("removeQueue", false),
        ("editUnsent", false),
        ("removeQueue", true),
    ] {
        let mut host = Host::native();
        host.send("hello");
        host.wait(47);
        let id = host.rows()[0].2.clone();
        host.act(json!({ "type": action, "promptId": id, "edit": extra }));
        assert!(host.rows().is_empty());
        assert!(!host.working());
        assert_eq!(host.sent.len(), 1);
    }
}

#[test]
fn a_terminal_chat_keeps_its_own_card() {
    let mut host = Host::native();
    host.core.state_mut().session.non_cli_mode = Some(false);
    host.send("hello");
    host.wait(120);
    assert_eq!(host.rows()[0].1, "");
}
