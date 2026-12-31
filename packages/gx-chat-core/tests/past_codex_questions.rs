//! A question Codex asked before another agent got the chat (GitHub #3598), or before Codex started
//! again: it is read in the chat, never answered on a card, and words typed for it are kept. A
//! question of the Codex that has the chat now stays open. Every test drives the chat core the way
//! a host does and reads the renderer document.

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatFrame, ChatRpcMethod, ChatSnapshotFrame, ChatStateFrame,
    ComposerBootRead, Effect, Event, RpcOutcome, StartConfig, UserAction,
};
use serde_json::{json, Value};

const PROJECT: &str = "ghostex-features";
const SESSION: &str = "s-moved";
const ASKED_AT: i64 = 1_798_500_000_000;
/// What gxserver sends while another agent has the chat.
const ALL_PAST: i64 = 253_402_300_799_000;

fn question(id: &str, at: i64, title: &str) -> Value {
    json!({
        "id": id, "role": "assistant", "source": "transcript", "timestamp": at,
        "blocks": [{ "type": "text", "text": "I am building the page meanwhile." }],
        "asyncQuestions": [{ "title": title, "options": ["Dark", "Light"] }],
    })
}

struct Chat {
    core: ChatCore,
    seq: i64,
    now_ms: f64,
}

impl Chat {
    fn open(agent: &str, since: Value, messages: Value) -> Self {
        let mut chat = Self {
            core: ChatCore::new(),
            seq: 1,
            now_ms: 1_798_700_000_000.0,
        };
        let start: StartConfig = serde_json::from_value(
            json!({ "clientId": "client-1", "projectId": PROJECT, "sessionId": SESSION }),
        )
        .expect("the start config parses");
        chat.drive(Event::Start(Box::new(start)));
        let boot: ComposerBootRead = serde_json::from_value(
            json!({ "sessionKey": format!("{PROJECT}:{SESSION}"), "clientId": "client-1" }),
        )
        .expect("the boot read parses");
        let effects = chat.drive(Event::ComposerBootRead(Box::new(boot)));
        chat.answer_reads(effects);
        let frame: ChatSnapshotFrame = serde_json::from_value(json!({
            "projectId": PROJECT, "sessionId": SESSION, "serverId": "server-1",
            "protocolVersion": 1, "epoch": 1, "seq": 1, "status": "ready", "agent": agent,
            "messages": messages, "hasMore": false, "beforeOffset": 0,
            "asyncQuestionsSince": since, "retiredAsyncQuestionIds": [],
        }))
        .expect("the frame parses");
        let effects = chat.drive(Event::Frame(Box::new(ChatFrame::Snapshot(Box::new(frame)))));
        chat.answer_reads(effects);
        chat
    }

    /// This computer has nothing saved for the chat.
    fn answer_reads(&mut self, effects: Vec<Effect>) {
        for effect in effects {
            let keys = match effect {
                Effect::ReadStorage { key } => vec![key],
                Effect::ReadStorageBatch { keys } => keys,
                _ => continue,
            };
            for key in keys {
                let more = self.drive(Event::StorageLoaded { key, value: None });
                self.answer_reads(more);
            }
        }
    }

    fn drive(&mut self, event: Event) -> Vec<Effect> {
        self.core.handle(event, ChatContext::at(self.now_ms))
    }

    /// gxserver's next word on which questions are past.
    fn since(&mut self, since: i64) -> Vec<Effect> {
        self.seq += 1;
        let frame: ChatStateFrame = serde_json::from_value(json!({
            "projectId": PROJECT, "sessionId": SESSION, "serverId": "server-1",
            "protocolVersion": 1, "epoch": 1, "seq": self.seq, "status": "ready",
            "asyncQuestionsSince": since, "retiredAsyncQuestionIds": [],
        }))
        .expect("the frame parses");
        self.drive(Event::Frame(Box::new(ChatFrame::State(Box::new(frame)))))
    }

    fn act(&mut self, action: Value) -> Vec<Effect> {
        let action: UserAction = serde_json::from_value(action).expect("the action parses");
        self.now_ms += 1_000.0;
        self.drive(Event::Action(Box::new(action)))
    }

    fn document(&self) -> Value {
        serde_json::to_value(self.core.document()).expect("the document is JSON")
    }

    fn open_question(&self) -> Option<String> {
        self.document()["asyncQuestions"]["question"]["key"]
            .as_str()
            .map(str::to_string)
    }
}

fn message_box(effects: &[Effect]) -> Option<&str> {
    effects.iter().find_map(|effect| match effect {
        Effect::SetComposerText { content, .. } => Some(content.as_str()),
        _ => None,
    })
}

#[test]
fn an_earlier_agents_question_is_read_in_the_chat_and_never_open() {
    let chat = Chat::open(
        "antigravity",
        json!(ALL_PAST),
        json!([question("q", ASKED_AT, "Which theme?")]),
    );
    assert_eq!(chat.open_question(), None);
    let drawn = chat.document().to_string();
    assert!(
        drawn.contains("Question from Codex: Which theme?"),
        "{drawn}"
    );
    assert!(drawn.contains("- Light"));
}

#[test]
fn an_answered_question_is_not_written_out_again() {
    let chat = Chat::open(
        "antigravity",
        json!(ALL_PAST),
        json!([question("q", ASKED_AT, "Which theme?"), {
            "id": "a", "role": "user", "source": "transcript", "timestamp": ASKED_AT + 1,
            "blocks": [{ "type": "text", "text": "> Which theme?\n\nDark" }],
        }]),
    );
    assert_eq!(chat.open_question(), None);
    assert!(!chat.document().to_string().contains("Question from Codex"));
}

/// The question of the Codex that has the chat now is the one thing this must never take away.
#[test]
fn the_running_codexs_question_stays_open_and_is_sent() {
    let since = ASKED_AT + 1_000;
    let mut chat = Chat::open(
        "codex",
        json!(since),
        json!([
            question("old", ASKED_AT, "Which theme?"),
            question("new", since, "Which font?"),
        ]),
    );
    assert_eq!(chat.open_question().as_deref(), Some("new:0"));
    chat.act(json!({ "type": "asyncQuestionText", "key": "new:0", "text": "Inter" }));
    let effects = chat.since(since);
    assert_eq!(message_box(&effects), None, "its words stay on its card");
    assert_eq!(chat.document()["asyncQuestions"]["answer"], "Inter");
    let effects = chat.act(json!({ "type": "asyncQuestionSend" }));
    assert!(effects.iter().any(|effect| matches!(effect,
        Effect::SendRpc { method: ChatRpcMethod::AnswerSessionChatPrompt, params, .. }
            if params["kind"] == "asyncQuestion" && params["questionId"] == "new:0"
                && params["text"] == "Inter")));
}

#[test]
fn words_typed_for_a_question_that_goes_away_move_to_the_message_box() {
    let mut chat = Chat::open(
        "codex",
        json!(ASKED_AT),
        json!([question("q", ASKED_AT, "Which theme?")]),
    );
    chat.act(json!({ "type": "asyncQuestionText", "key": "q:0", "text": "Dark, but softer" }));
    let effects = chat.since(ALL_PAST);
    assert_eq!(chat.open_question(), None);
    assert_eq!(message_box(&effects), Some("Dark, but softer"));
    let drawn = chat.document().to_string();
    assert!(drawn.contains("so it was not sent. Your words are in the message box."));
    assert_eq!(message_box(&chat.since(ALL_PAST)), None, "only once");
}

#[test]
fn an_answer_refused_on_its_way_keeps_its_words() {
    let mut chat = Chat::open(
        "codex",
        json!(ASKED_AT),
        json!([question("q", ASKED_AT, "Which theme?")]),
    );
    chat.act(json!({ "type": "asyncQuestionText", "key": "q:0", "text": "Dark, but softer" }));
    let effects = chat.act(json!({ "type": "asyncQuestionSend" }));
    let request_id = effects
        .iter()
        .find_map(|effect| match effect {
            Effect::SendRpc {
                request_id, method, ..
            } if *method == ChatRpcMethod::AnswerSessionChatPrompt => Some(*request_id),
            _ => None,
        })
        .expect("the answer goes to gxserver");
    // The agent changes while the answer is on its way: it may still have arrived.
    assert_eq!(message_box(&chat.since(ALL_PAST)), None);
    let effects = chat.drive(Event::RpcSettled {
        request_id,
        outcome: Box::new(RpcOutcome::Err {
            code: Some("conflict".into()),
            message: "Codex doesn't have this chat any more.".into(),
            endpoint: Some("/api/answerSessionChatPrompt".into()),
        }),
    });
    assert_eq!(message_box(&effects), Some("Dark, but softer"));
}
