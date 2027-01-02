//! A message sent while a phone changes networks: its connection to the session's computer is lost
//! under it and the next one is there a few seconds later. It waits that long and goes on the new
//! connection under the same id, and only when none comes in time is it held for the computer
//! (`session/computer.rs`, `may_try`), or stays in the chat as "Not sent" when nothing can hold it.
//! One that arrived although its answer was lost says so (`composer/arrived.rs`).

use ghostex_gx_chat_core::session::computer::SessionComputer;
use ghostex_gx_chat_core::session::persistence;
use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome, StorageKey, TranscriptItem,
    UserAction,
};
use serde_json::{json, Value};

/// How long the phone lets a message try when no other computer can hold it, and when one can.
const ALONE_MS: f64 = 75_000.0;
const WITH_HOLDER_MS: f64 = 15_000.0;

/// The phone's half: it performs what the core asks and leaves the computer's answers to the test.
struct Phone {
    core: ChatCore,
    now_ms: f64,
    turn: u128,
    computer: SessionComputer,
    /// The calls still waiting for an answer.
    out: Vec<(u64, ChatRpcMethod, Value)>,
    /// Every such call ever made.
    calls: Vec<(ChatRpcMethod, Value)>,
    boxed: Vec<String>,
    /// The other actions the host was asked for, and the toasts.
    asked: Vec<(String, Value)>,
    toasts: Vec<String>,
    /// What another computer says it holds.
    held: Vec<Value>,
    /// That computer can't be reached itself.
    holder_away: bool,
    /// The questions for its list get no answer: these are out.
    list_hangs: bool,
    lists: Vec<u64>,
    /// The device takes its time to write: what is written is said later ([`Phone::has_written`]).
    slow_disk: bool,
    writes: Vec<Event>,
    /// The device's record of messages that are not delivered yet.
    record: Option<(StorageKey, String)>,
}

impl Phone {
    fn new(send_wait_ms: Option<f64>) -> Self {
        let mut phone = Self::untold(send_wait_ms);
        phone.tell();
        phone
    }

    /// The chat was just opened and knows nothing of its computer yet.
    fn untold(send_wait_ms: Option<f64>) -> Self {
        let mut core = ChatCore::new();
        core.state_mut().session.agent = Some("claude".into());
        core.state_mut().core.controller_started = true;
        Self {
            core,
            now_ms: 1_798_700_400_000.0,
            turn: 0,
            computer: SessionComputer {
                name: "Windows PC".into(),
                remote: true,
                pairing: Some("pairing-1".into()),
                send_wait_ms,
                ..Default::default()
            },
            out: Vec::new(),
            calls: Vec::new(),
            boxed: Vec::new(),
            asked: Vec::new(),
            toasts: Vec::new(),
            held: Vec::new(),
            holder_away: false,
            list_hangs: false,
            lists: Vec::new(),
            slow_disk: false,
            writes: Vec::new(),
            record: None,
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
        let mut events = vec![event];
        for _ in 0..60 {
            if events.is_empty() {
                return;
            }
            let mut next = Vec::new();
            for event in std::mem::take(&mut events) {
                let context = self.context();
                for effect in self.core.handle(event, context) {
                    match effect {
                        Effect::WriteStorage { key, value, .. } => {
                            if value
                                .as_ref()
                                .is_some_and(|value| value.contains("untilMs"))
                            {
                                self.record = value.map(|value| (key.clone(), value));
                            } else if matches!(&self.record, Some((kept, _)) if *kept == key) {
                                self.record = None;
                            }
                            next.push(Event::StorageWritten { key, error: None });
                        }
                        Effect::FlushStorage { store } => next.push(Event::StorageWritten {
                            key: StorageKey {
                                store,
                                suffix: String::new(),
                            },
                            error: None,
                        }),
                        Effect::SendRpc {
                            request_id,
                            method,
                            params,
                        } if matches!(
                            method,
                            ChatRpcMethod::SetSessionChatDraft
                                | ChatRpcMethod::SendSessionChatMessage
                                | ChatRpcMethod::QueueSessionChatPrompt
                                | ChatRpcMethod::HoldSessionChatSend
                                | ChatRpcMethod::HoldSessionChatAnswer
                                | ChatRpcMethod::CancelHeldSessionChatSend
                                | ChatRpcMethod::StartSideChat
                        ) =>
                        {
                            self.calls.push((method.clone(), (*params).clone()));
                            self.out.push((request_id, method, *params));
                        }
                        Effect::SendRpc {
                            request_id,
                            method: ChatRpcMethod::ListHeldSessionChatSends,
                            ..
                        } if self.list_hangs => self.lists.push(request_id),
                        Effect::SendRpc {
                            request_id,
                            method: ChatRpcMethod::ListHeldSessionChatSends,
                            ..
                        } => next.push(Event::RpcSettled {
                            request_id,
                            outcome: Box::new(if self.holder_away {
                                RpcOutcome::Err {
                                    code: Some("unreachable".into()),
                                    message: "none".into(),
                                    endpoint: None,
                                }
                            } else {
                                RpcOutcome::Ok {
                                    result: json!({ "sends": self.held }),
                                }
                            }),
                        }),
                        Effect::SendRpc { request_id, .. } => next.push(Event::RpcSettled {
                            request_id,
                            outcome: Box::new(RpcOutcome::Ok { result: json!({}) }),
                        }),
                        Effect::HostAction { action, params } if action == "submissionFailed" => {
                            self.boxed
                                .push(params["text"].as_str().unwrap_or("").to_string());
                        }
                        Effect::HostAction { action, params } => self.asked.push((action, *params)),
                        Effect::Toast { message, .. } => self.toasts.push(message),
                        _ => {}
                    }
                }
            }
            if self.slow_disk {
                let written = |event: &mut Event| matches!(event, Event::StorageWritten { .. });
                self.writes.extend(next.extract_if(.., written));
            }
            events = next;
        }
        panic!("the core never settled");
    }

    /// What the device was asked to write is written.
    fn has_written(&mut self) {
        self.slow_disk = false;
        for event in std::mem::take(&mut self.writes) {
            self.drive(event);
        }
    }

    fn tell(&mut self) {
        let computer = self.computer.clone();
        self.drive(Event::ComputerChanged(Some(computer)));
    }

    fn offline(&mut self, offline: bool) {
        self.computer.offline = offline;
        self.tell();
    }

    /// The computer gave a sign: its connection is there again, whether or not anybody noticed it was gone.
    fn answers(&mut self) {
        self.computer.answered_at_ms = Some(self.now_ms);
        self.tell();
    }

    fn send(&mut self, text: &str, id: &str) {
        let action: UserAction = serde_json::from_value(json!({ "type": "send", "text": text,
            "sendRequestId": id, "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } }))
        .expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    /// Stash: into the queue, paused from the first moment.
    fn stash(&mut self, text: &str, id: &str) {
        self.core.state_mut().session.queue_paused = true;
        *self.core.state_mut().session.queue_prompts = Some(Vec::new());
        let action: UserAction = serde_json::from_value(json!({ "type": "queue", "paused": true,
            "text": text, "sendRequestId": id,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } }))
        .expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    /// The oldest call still out, which has to be `method`, gets its answer.
    fn answer(&mut self, method: ChatRpcMethod, outcome: RpcOutcome) {
        assert!(
            !self.out.is_empty(),
            "no call is out for {method:?}, made: {:?}",
            self.calls
        );
        let (request_id, asked, _) = self.out.remove(0);
        assert_eq!(asked, method);
        self.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        });
    }

    /// The questions for the other computer's list that hung are answered after all.
    fn late_lists(&mut self, sends: &[Value]) {
        for request_id in std::mem::take(&mut self.lists) {
            self.drive(Event::RpcSettled {
                request_id,
                outcome: Box::new(RpcOutcome::Ok {
                    result: json!({ "sends": sends }),
                }),
            });
        }
    }

    fn ok(&mut self, method: ChatRpcMethod) {
        self.answer(method, RpcOutcome::Ok { result: json!({}) });
    }

    fn lost(&mut self, method: ChatRpcMethod) {
        self.refused(method, "unreachable");
    }

    fn refused(&mut self, method: ChatRpcMethod, code: &str) {
        self.answer(
            method,
            RpcOutcome::Err {
                code: Some(code.to_string()),
                message: "none".to_string(),
                endpoint: None,
            },
        );
    }

    fn wait(&mut self, ms: f64) {
        self.now_ms += ms;
        self.drive(Event::Tick);
    }

    /// The `sendRequestId`s the calls of `method` went under, in order.
    fn ids(&self, method: ChatRpcMethod) -> Vec<&str> {
        self.calls
            .iter()
            .filter(|(called, _)| *called == method)
            .map(|(_, params)| params["sendRequestId"].as_str().unwrap_or(""))
            .collect()
    }

    fn called(&self, method: ChatRpcMethod) -> usize {
        self.ids(method).len()
    }

    /// The messages the chat shows, in order: their words and what stands under them.
    fn rows(&mut self) -> Vec<(String, Value)> {
        let context = self.context();
        ghostex_gx_chat_core::transcript::rows::rows(self.core.state(), &context)
            .into_iter()
            .filter_map(|item| match item {
                TranscriptItem::Message { message } => {
                    let message = serde_json::to_value(&message).unwrap();
                    let shown = message.to_string();
                    // Stop draws a line of its own.
                    if shown.contains("Interrupted the agent") {
                        return None;
                    }
                    let text = WORDS
                        .iter()
                        .find(|word| shown.contains(*word))
                        .unwrap_or_else(|| panic!("a message of the test: {shown}"));
                    Some((text.to_string(), message["startupDelivery"].clone()))
                }
                _ => None,
            })
            .collect()
    }

    /// What the only message's row says while it waits.
    fn says(&mut self) -> String {
        self.rows()[0].1.to_string()
    }

    /// The messages that say "Not sent", in order.
    fn not_sent(&mut self) -> Vec<String> {
        self.rows()
            .into_iter()
            .filter(|(_, under)| {
                under["state"] == "failed"
                    && under["promptId"]
                        .as_str()
                        .unwrap_or("")
                        .starts_with("unsent:")
            })
            .map(|(text, _)| text)
            .collect()
    }

    /// The app as it is on a phone: it keeps a message that nothing else can hold.
    fn keeping() -> Self {
        let mut phone = Self::new(Some(ALONE_MS));
        phone.computer.keeps_sends = true;
        phone.tell();
        phone
    }

    /// The app is closed here and opened again, with nothing known yet of what the computer can do.
    fn reopened(&self, offline: bool) -> Self {
        let (key, record) = self.record.clone().expect("the device keeps it");
        let mut again = Self::new(None);
        again.now_ms = self.now_ms + 5_000.0;
        again.computer.keeps_sends = true;
        again.offline(offline);
        again.drive(Event::StorageLoaded {
            key,
            value: Some(record),
        });
        again
    }

    /// The chat box has the words that came back, and its draft is stored.
    fn takes_back(&mut self, text: &str) {
        for action in [
            json!({ "type": "restoreSubmission", "text": text, "current": "" }),
            json!({ "type": "editDraft", "text": text,
                "draftVersion": { "draftId": "draft-9", "revision": 2 } }),
        ] {
            let action: UserAction = serde_json::from_value(action).expect("the action parses");
            self.drive(Event::Action(Box::new(action)));
        }
        self.wait(1_000.0);
    }

    /// No call that is out gets through.
    fn lose_all(&mut self) {
        for (request_id, method, _) in std::mem::take(&mut self.out) {
            let code = if method == Hold {
                "noHoldComputer"
            } else {
                "unreachable"
            };
            self.drive(Event::RpcSettled {
                request_id,
                outcome: Box::new(RpcOutcome::Err {
                    code: Some(code.into()),
                    message: "none".into(),
                    endpoint: None,
                }),
            });
        }
    }

    /// The chat as the device stores it to draw it at once the next time.
    fn chat_copy(&self) -> String {
        let sends = persistence::kept_sends(self.core.state());
        assert!(!sends.is_empty(), "the copy has what was just sent");
        json!({
            "key": "retained-1", "savedAt": self.now_ms as i64, "requestedWindow": 300,
            "pendingSends": sends,
            "snapshot": {
                "projectId": "project-1", "sessionId": "session-1", "serverId": "server-1",
                "protocolVersion": 1, "epoch": 1, "seq": 1, "status": "ready", "messages": [],
                "hasMore": false, "beforeOffset": 0,
            },
        })
        .to_string()
    }

    /// The computer has been away for a while, and no other one can hold a message for it.
    fn away_for_long(&mut self) {
        self.offline(true);
        self.wait(ALONE_MS + 10_000.0);
    }

    /// The messages that say "Sends when Windows PC is back.", in order.
    fn kept(&mut self) -> Vec<String> {
        self.rows()
            .into_iter()
            .filter(|(_, under)| {
                under["state"] == "held" && under["waitReason"] == "Sends when Windows PC is back."
            })
            .map(|(text, _)| text)
            .collect()
    }

    /// The row's Retry, Edit (`editUnsent`) or Remove (`removeQueue`).
    fn press(&mut self, kind: &str, text: &str) {
        let rows = self.rows();
        let (_, under) = rows
            .iter()
            .find(|(shown, _)| shown == text)
            .expect("the message has its row");
        let action: UserAction =
            serde_json::from_value(json!({ "type": kind, "promptId": under["promptId"] }))
                .expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    /// Sent without a connection, and none came in time.
    fn give_up(&mut self, text: &str, id: &str) {
        self.send(text, id);
        self.ok(Save);
        self.offline(true);
        self.wait(ALONE_MS);
        assert_eq!(self.ids(Hold).last(), Some(&id));
        self.out.retain(|(_, method, _)| *method == Hold);
        self.refused(Hold, "noHoldComputer");
    }

    fn says_of_it(&mut self, answer: Value) {
        self.answer(Ask, RpcOutcome::Ok { result: answer });
    }
}

/// Every message of these tests, longer ones first.
const WORDS: [&str; 6] = [
    "message 0",
    "message 1",
    "message 2",
    "hello",
    "second",
    "third",
];

use ChatRpcMethod::{
    CancelHeldSessionChatSend as Unhold, HoldSessionChatAnswer as Ask, HoldSessionChatSend as Hold,
    QueueSessionChatPrompt as Queue, SendSessionChatMessage as Send, SetSessionChatDraft as Save,
};

#[test]
fn a_message_whose_save_was_lost_goes_on_the_new_connection() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.lost(Save);
    assert!(phone.boxed.is_empty());
    assert_eq!(phone.called(Hold), 0);
    assert!(phone.says().contains("Connecting to Windows PC."));
    phone.wait(2_000.0);
    phone.ok(Save);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1"]);
    assert_eq!(phone.called(Hold), 0);
    assert!(phone.boxed.is_empty());
}

#[test]
fn a_message_that_may_have_arrived_goes_again_only_under_its_id() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    // Typed or not: only the answer was lost. gxserver answers the id it already delivered.
    phone.lost(Send);
    phone.wait(2_000.0);
    phone.lost(Send);
    phone.wait(2_000.0);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1", "id-1", "id-1"]);
    assert_eq!(phone.called(Hold), 0);
    assert!(phone.boxed.is_empty());
    phone.wait(ALONE_MS);
    assert!(phone.out.is_empty(), "nothing is left to send");
}

#[test]
fn a_computer_that_turns_offline_under_a_message_leaves_it_waiting_and_its_return_sends_it() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.wait(8_000.0);
    phone.offline(true);
    assert_eq!(phone.called(Hold), 0, "its call is still out");
    phone.lost(Send);
    assert_eq!(phone.called(Send), 1);
    phone.offline(false);
    assert_eq!(phone.ids(Send), ["id-1", "id-1"], "not after its timer");
    phone.ok(Send);
    assert!(phone.boxed.is_empty());
}

#[test]
fn a_message_sent_just_after_the_connection_was_lost_waits_too() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.offline(true);
    phone.wait(3_000.0);
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.ok(Send);
    assert_eq!(phone.called(Hold), 0);
    assert!(phone.boxed.is_empty());
}

#[test]
fn without_a_connection_in_time_the_message_says_not_sent_and_its_retry_keeps_the_id() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    phone.wait(ALONE_MS - 1_000.0);
    assert_eq!(phone.called(Hold), 0);
    // Its call never came back at all.
    phone.wait(1_000.0);
    assert_eq!(phone.ids(Hold), ["id-1"]);
    phone.out.remove(0);
    phone.refused(Hold, "noHoldComputer");
    assert!(phone.boxed.is_empty());
    assert_eq!(phone.not_sent(), ["hello"]);
    assert!(phone
        .says()
        .contains("Not sent. Windows PC can’t be reached."));
    // Still away: Retry has the phone connect and gives the message its whole time again.
    phone.press("retryQueue", "hello");
    assert_eq!(phone.asked.last().unwrap().0, "reconnectComputer");
    assert_eq!(phone.ids(Send), ["id-1", "id-1"]);
    phone.lost(Send);
    phone.wait(5_000.0);
    phone.offline(false);
    phone.out.retain(|(_, method, _)| *method == Send);
    phone.ok(Send);
    assert!(phone.ids(Send).iter().all(|id| *id == "id-1"));
    assert_eq!(phone.called(Hold), 1);
    assert!(phone.not_sent().is_empty());
}

#[test]
fn two_messages_without_a_connection_are_two_rows_and_a_retry_keeps_their_order() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.wait(400.0);
    phone.send("second", "id-2");
    phone.offline(true);
    phone.wait(ALONE_MS);
    // One after the other: two calls at once can change places on their way.
    assert_eq!(phone.ids(Hold), ["id-1"]);
    phone.out.retain(|(_, method, _)| *method == Hold);
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.ids(Hold), ["id-1", "id-2"]);
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.not_sent(), ["hello", "second"]);
    assert!(phone.boxed.is_empty());
    phone.offline(false);
    phone.out.clear();
    phone.press("retryQueue", "second");
    phone.ok(Send);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1", "id-1", "id-2"]);
    assert!(phone.not_sent().is_empty());
}

#[test]
fn a_message_that_did_arrive_is_a_sent_one_again_once_its_computer_is_back() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    assert_eq!(phone.called(Ask), 0, "nobody can be asked yet");
    phone.offline(false);
    assert_eq!(phone.ids(Ask), ["id-1"]);
    phone.says_of_it(json!({ "sent": true, "waiting": false }));
    let rows = phone.rows();
    assert_eq!(rows.len(), 1, "it stays in the chat");
    assert!(
        rows[0].1.is_null(),
        "and nothing stands under it: {}",
        rows[0].1
    );
    assert!(phone.toasts.is_empty());
    phone.wait(60_000.0);
    assert_eq!(phone.called(Send), 1);
    assert_eq!(phone.called(Ask), 1);
}

#[test]
fn a_message_that_did_not_arrive_stays_not_sent_and_is_asked_about_once_more() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    // Being typed right now, as far as the computer knows, then not.
    phone.says_of_it(json!({ "sent": false, "waiting": true }));
    phone.wait(1_000.0);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.wait(60_000.0);
    assert_eq!(phone.called(Ask), 2);
    // The first copy can come late over the connection before.
    phone.wait(60_000.0);
    assert_eq!(phone.called(Ask), 3);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.wait(3_600_000.0);
    assert_eq!(phone.called(Ask), 3);
    assert_eq!(phone.not_sent(), ["hello"]);
    // Edit asks anew: nobody asked for an hour.
    phone.press("editUnsent", "hello");
    assert_eq!(phone.called(Ask), 4);
    assert!(phone.boxed.is_empty());
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    assert_eq!(phone.boxed, ["hello"]);
    assert!(phone.toasts.is_empty());
}

#[test]
fn a_message_that_came_late_over_the_connection_before_is_a_sent_one_too() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.press("removeQueue", "hello");
    phone.says_of_it(json!({ "sent": true, "waiting": false }));
    assert_eq!(
        phone.toasts,
        ["Too late: Windows PC already has this message."]
    );
    assert_eq!(phone.rows().len(), 1);
    assert!(phone.not_sent().is_empty());
}

#[test]
fn a_computer_that_cannot_tell_says_so_when_the_message_is_taken_back() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.says_of_it(json!({ "sent": false, "waiting": false, "unknown": true }));
    assert_eq!(phone.not_sent(), ["hello"]);
    phone.press("editUnsent", "hello");
    phone.says_of_it(json!({ "sent": false, "waiting": false, "unknown": true }));
    assert_eq!(phone.boxed, ["hello"]);
    assert_eq!(phone.toasts, ["The agent may already have this message."]);
}

#[test]
fn the_row_names_the_computer_whatever_it_is_called() {
    for name in ["Windows PC", "native-mac", "build_server--2"] {
        let mut phone = Phone::new(Some(ALONE_MS));
        phone.computer.name = name.to_string();
        phone.give_up("hello", "id-1");
        let says = phone.says();
        assert!(
            says.contains(&format!("Not sent. {name} can’t be reached.")),
            "{says}"
        );
        phone.offline(false);
        phone.press("editUnsent", "hello");
        let says = phone.says();
        assert!(
            says.contains(&format!("Checking whether {name} already has it…")),
            "{says}"
        );
    }
}

#[test]
fn edit_and_remove_say_so_when_the_message_arrived_after_all() {
    for kind in ["editUnsent", "removeQueue"] {
        let mut phone = Phone::new(Some(ALONE_MS));
        phone.give_up("hello", "id-1");
        phone.offline(false);
        phone.press(kind, "hello");
        let says = phone.says();
        assert!(
            says.contains("Checking whether Windows PC already has it"),
            "{kind}: {says}, box {:?}, out {:?}",
            phone.boxed,
            phone.out
        );
        assert!(phone.boxed.is_empty(), "not before the answer");
        phone.says_of_it(json!({ "sent": true, "waiting": false }));
        assert!(phone.boxed.is_empty());
        assert_eq!(
            phone.toasts,
            ["Too late: Windows PC already has this message."]
        );
        assert_eq!(phone.rows().len(), 1);
        assert!(phone.not_sent().is_empty());
    }
}

#[test]
fn edit_without_a_connection_goes_ahead_and_the_same_words_stay_the_same_message() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.press("editUnsent", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    assert!(phone.toasts[0].contains("The agent may already have this message"));
    phone.offline(false);
    // A computer with an older Ghostex can't take it back.
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.send("hello", "id-2");
    phone.ok(Save);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1", "id-1"]);
}

#[test]
fn a_wish_does_not_wait_long_for_a_computer_that_does_not_answer() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.press("removeQueue", "hello");
    phone.wait(3_000.0);
    assert!(phone.rows().is_empty());
    assert_eq!(phone.toasts.len(), 1);
    // Its answer finds nothing to change.
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    assert!(phone.rows().is_empty() && phone.boxed.is_empty());
}

#[test]
fn a_late_answer_to_the_first_call_takes_the_message_off_hold_or_clears_its_row() {
    for row in [true, false] {
        let mut phone = Phone::new(Some(ALONE_MS));
        phone.send("hello", "id-1");
        phone.ok(Save);
        phone.offline(true);
        phone.wait(ALONE_MS);
        let first = phone.out.remove(0);
        assert_eq!(first.1, Send);
        if row {
            phone.refused(Hold, "noHoldComputer");
            assert_eq!(phone.not_sent(), ["hello"]);
        } else {
            let held =
                json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
            phone.answer(
                Hold,
                RpcOutcome::Ok {
                    result: json!({ "held": held }),
                },
            );
        }
        phone.out.insert(0, first);
        phone.ok(Send);
        assert!(phone.not_sent().is_empty());
        assert_eq!(phone.called(Unhold), usize::from(!row));
        assert!(phone.boxed.is_empty());
    }
}

#[test]
fn stop_ends_a_message_that_waits_for_its_connection() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    let stop: UserAction = serde_json::from_value(json!({ "type": "interrupt" })).unwrap();
    phone.drive(Event::Action(Box::new(stop)));
    let (_, given_up) = phone
        .asked
        .iter()
        .find(|(action, _)| action == "giveUpSend")
        .expect("the phone is told");
    assert_eq!(given_up["sendRequestId"], "id-1");
    // Which ends its call.
    phone.lost(Send);
    assert_eq!(phone.boxed, ["hello"]);
    phone.offline(false);
    phone.wait(ALONE_MS);
    assert_eq!(phone.called(Send), 1);
    assert_eq!(phone.called(Hold), 0);
}

#[test]
fn stop_with_several_waiting_keeps_the_one_that_may_have_arrived_apart() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.send("second", "id-2");
    phone.send("third", "id-3");
    phone.offline(true);
    let stop: UserAction = serde_json::from_value(json!({ "type": "interrupt" })).unwrap();
    phone.drive(Event::Action(Box::new(stop)));
    phone.lost(Send);
    // Those that never left are the chat box's again, as one text.
    assert_eq!(phone.boxed, ["second\nthird"]);
    assert_eq!(phone.not_sent(), ["hello"]);
    assert!(phone.says().contains("Not sent. You stopped it."));
    phone.offline(false);
    assert_eq!(phone.ids(Ask), ["id-1"]);
    phone.says_of_it(json!({ "sent": true, "waiting": false }));
    assert!(phone.not_sent().is_empty());
    phone.wait(ALONE_MS);
    assert_eq!(phone.called(Send), 1);
    assert_eq!(phone.called(Hold), 0);
}

#[test]
fn a_new_message_goes_past_one_that_says_not_sent() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.send("second", "id-2");
    phone.ok(Save);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1", "id-2"]);
    assert_eq!(phone.not_sent(), ["hello"], "nobody pressed its Retry");
}

#[test]
fn the_time_in_the_background_does_not_count() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    // Locked for ten minutes: the first thing that happens is the overdue timer.
    phone.wait(600_000.0);
    assert_eq!(phone.called(Hold), 0);
    // Locked again just before the time is over, and the chat says that it is back.
    phone.wait(ALONE_MS - 2_000.0);
    phone.drive(Event::Visibility { shown: false });
    phone.drive(Event::Visibility { shown: true });
    phone.wait(3_000.0);
    assert_eq!(phone.called(Hold), 0);
    phone.wait(ALONE_MS - 3_000.0);
    assert_eq!(phone.called(Hold), 1);
}

#[test]
fn a_new_message_lines_up_behind_those_another_computer_holds() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.out.remove(0);
    let held = json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.offline(false);
    phone.send("second", "id-2");
    assert_eq!(phone.ids(Hold), ["id-1", "id-2"]);
    assert_eq!(phone.called(Send), 1);
    // The holder itself is out of reach now: the message goes past what it still has.
    phone.refused(Hold, "noHoldComputer");
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1", "id-2"]);
    assert!(phone.not_sent().is_empty());
}

#[test]
fn a_message_is_not_lost_when_the_app_closes_before_it_is_held() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    phone.wait(ALONE_MS);
    assert_eq!(phone.called(Hold), 1);
    let (key, record) = phone.record.clone().expect("the device keeps it");
    let mut again = Phone::new(Some(ALONE_MS));
    again.offline(true);
    let load = |key: &StorageKey, record: &str| Event::StorageLoaded {
        key: key.clone(),
        value: Some(record.to_string()),
    };
    again.drive(load(&key, &record));
    assert_eq!(again.not_sent(), ["hello"]);
    // Another computer did take it before the app closed: its row is the one that counts.
    again.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    again.offline(false);
    assert!(again.not_sent().is_empty());
    assert_eq!(again.rows().len(), 1);
}

#[test]
fn messages_sent_while_the_network_comes_and_goes_arrive_once_and_in_order() {
    let mut phone = Phone::new(Some(ALONE_MS));
    // What gxserver typed. It delivers one `sendRequestId` once, however often it is asked.
    let mut typed: Vec<String> = Vec::new();
    let mut lost_after_typing = false;
    // Gone for 5 s and back for 5 s, three times; the phone replaces its connection as it returns,
    // which cuts off what was out.
    for second in 0..30 {
        let up = (second / 5) % 2 == 1;
        if second % 5 == 0 {
            phone.offline(!up);
        }
        if second < 3 {
            phone.send(&format!("message {second}"), &format!("id-{second}"));
        }
        while let Some((_, method, params)) = phone.out.first().cloned() {
            let id = params["sendRequestId"].as_str().unwrap_or("").to_string();
            let arrives = method == Send && (up || second % 5 == 4);
            if arrives && !typed.contains(&id) {
                typed.push(id);
                // The first message arrived and only its answer was lost.
                if !lost_after_typing {
                    lost_after_typing = true;
                    phone.lost(Send);
                    continue;
                }
            }
            if up {
                phone.ok(method);
            } else if second % 5 == 4 {
                phone.lost(method);
            } else {
                break;
            }
        }
        phone.wait(1_000.0);
    }
    assert!(lost_after_typing);
    assert_eq!(typed, ["id-0", "id-1", "id-2"]);
    assert_eq!(phone.called(Hold), 0);
    assert!(phone.boxed.is_empty());
    assert!(phone.out.is_empty(), "nothing is left to send");
}

#[test]
fn a_slow_answer_does_not_use_up_the_time_for_a_connection_lost_later() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.wait(ALONE_MS + 25_000.0);
    phone.offline(true);
    phone.lost(Send);
    assert_eq!(phone.called(Hold), 0);
    phone.wait(ALONE_MS - 1_000.0);
    assert_eq!(phone.called(Hold), 0);
    phone.wait(1_000.0);
    assert_eq!(phone.ids(Hold), ["id-1"]);
}

#[test]
fn a_message_waiting_to_go_again_says_not_sent_when_the_time_is_over() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.offline(true);
    let mut waited = 0.0;
    while phone.called(Hold) == 0 {
        assert!(waited <= ALONE_MS, "it still tries after {waited} ms");
        if phone
            .out
            .first()
            .is_some_and(|(_, method, _)| *method == Save)
        {
            phone.lost(Save);
        }
        phone.wait(1_000.0);
        waited += 1_000.0;
    }
    assert!(waited >= ALONE_MS, "given up after only {waited} ms");
    phone.out.retain(|(_, method, _)| *method == Hold);
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.not_sent(), ["hello"]);
    assert_eq!(phone.called(Send), 0);
    // It never left, so nobody is asked about it.
    phone.offline(false);
    assert_eq!(phone.called(Ask), 0);
}

#[test]
fn a_computer_away_for_longer_gets_nothing_sent() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.offline(true);
    phone.wait(ALONE_MS);
    phone.send("hello", "id-1");
    assert_eq!(phone.called(Save), 0);
    assert_eq!(phone.ids(Hold), ["id-1"]);
}

#[test]
fn another_computer_that_can_hold_the_message_gets_it_after_its_shorter_time() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.wait(13_000.0);
    phone.offline(true);
    assert_eq!(phone.called(Hold), 0);
    // Its time counts from the moment the connection was lost.
    phone.wait(WITH_HOLDER_MS - 1_000.0);
    assert_eq!(phone.called(Hold), 0);
    phone.wait(1_000.0);
    // Under its id, so gxserver there types a copy that did arrive no second time.
    assert_eq!(phone.ids(Hold), ["id-1"]);
    assert!(phone.boxed.is_empty());
}

#[test]
fn a_host_that_holds_messages_itself_holds_them_at_once_as_before() {
    let mut desktop = Phone::new(None);
    desktop.send("hello", "id-1");
    desktop.lost(Save);
    assert_eq!(desktop.ids(Hold), ["id-1"]);
    let mut desktop = Phone::new(None);
    desktop.send("hello", "id-1");
    desktop.ok(Save);
    desktop.offline(true);
    assert_eq!(desktop.ids(Hold), ["id-1"]);
}

/// Two rows go again and Stop is pressed. The first call is answered, so `stop_head` never runs:
/// `start_next` gives the second one back as plain text, although its first call had left as well.
#[test]
fn stop_after_a_retry_of_two_keeps_the_id_of_the_one_that_may_have_arrived() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.out.clear();
    phone.give_up("second", "id-2");
    phone.offline(false);
    phone.out.clear();
    phone.press("retryQueue", "second");
    let stop: UserAction = serde_json::from_value(json!({ "type": "interrupt" })).unwrap();
    phone.drive(Event::Action(Box::new(stop)));
    phone.ok(Send);
    if phone.boxed.is_empty() {
        assert_eq!(phone.not_sent(), ["second"]);
    } else {
        // In the box again: the same words have to go under the first id.
        phone.send("second", "id-9");
        phone.ok(Save);
        assert_eq!(phone.ids(Send).last(), Some(&"id-2"));
    }
}

/// The computer of yours that holds messages took this one, but its answer was lost. The row says
/// "Not sent", Remove takes it away, and hours later the other computer delivers it.
#[test]
fn a_removed_message_is_taken_off_the_computer_whose_answer_was_lost() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    assert_eq!(phone.ids(Hold), ["id-1"]);
    phone.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    phone.lost(Hold);
    phone.wait(6_000.0);
    phone.press("removeQueue", "hello");
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
}

/// The same when Remove or Edit comes before the list, and when the held row itself was cancelled.
#[test]
fn a_message_taken_back_before_the_list_shows_it_comes_off_hold_when_it_does() {
    let held =
        || vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    let away = || {
        let mut phone = Phone::new(Some(WITH_HOLDER_MS));
        phone.offline(true);
        phone.wait(WITH_HOLDER_MS);
        phone.send("hello", "id-1");
        assert_eq!(phone.ids(Hold), ["id-1"]);
        phone
    };
    for kind in ["removeQueue", "editUnsent"] {
        let mut phone = away();
        phone.lost(Hold);
        // Not in the list yet when it is taken back.
        phone.press(kind, "hello");
        assert_eq!(phone.called(Unhold), 0);
        phone.held = held();
        phone.wait(6_000.0);
        assert_eq!(phone.called(Unhold), 1, "{kind}");
        assert!(phone.rows().is_empty(), "{kind}: it is not drawn again");
    }
    let mut phone = away();
    phone.press("removeQueue", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    phone.held = held();
    phone.lost(Hold);
    assert_eq!(phone.called(Unhold), 1);
    // Sent again unchanged meanwhile, it is wanted, and stays on hold.
    let mut phone = away();
    phone.press("removeQueue", "hello");
    phone.send("hello", "id-2");
    assert_eq!(phone.ids(Hold), ["id-1", "id-1"]);
    phone.held = held();
    phone.lost(Hold);
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 0);
}

/// A computer that holds nothing is asked for its list only a few times.
#[test]
fn an_unanswered_hold_is_looked_for_until_the_list_was_read_three_times() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.lost(Hold);
    for _ in 0..4 {
        phone.wait(6_000.0);
    }
    phone.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    phone.wait(60_000.0);
    assert_eq!(phone.not_sent(), ["hello"]);
    // The hold itself may have come late, so it is looked for once more, two minutes later.
    phone.wait(61_000.0);
    assert!(phone.not_sent().is_empty());
}

/// Remove found the copy on the other computer, but the call that takes it off hold got no answer:
/// it is still held there, so it has to be taken off again.
#[test]
fn a_copy_whose_cancel_got_no_answer_is_taken_off_hold_again() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.lost(Hold);
    phone.press("removeQueue", "hello");
    phone.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
    phone.lost(Unhold);
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 2);
    phone.held.clear();
    phone.ok(Unhold);
    phone.wait(60_000.0);
    assert_eq!(phone.called(Unhold), 2);
    assert!(phone.rows().is_empty());
}

/// The app closed right after Enter, and Ghostex on the computer was restarted while it typed the
/// message (an update does both): it can't tell, and the words must not go under a second id.
#[test]
fn a_message_of_an_earlier_run_nobody_can_tell_about_keeps_its_id() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    let (key, record) = phone.record.clone().expect("the device keeps it");
    let mut again = Phone::new(Some(ALONE_MS));
    again.drive(Event::StorageLoaded {
        key,
        value: Some(record),
    });
    again.wait(1_000.0);
    assert_eq!(again.ids(Ask), ["id-1"]);
    again.says_of_it(json!({ "sent": false, "waiting": false, "unknown": true }));
    assert_eq!(again.toasts, ["The agent may already have this message."]);
    // The words are in the chat box again. Sent unchanged, they are the same message.
    again.send("hello", "id-9");
    again.ok(Save);
    assert_eq!(again.ids(Send), ["id-1"]);
}

/// The delivery that ran when the message was taken back failed, so it is on hold again.
#[test]
fn a_message_taken_back_while_it_was_being_delivered_comes_off_hold_afterwards() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    let held = json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.press("removeQueue", "hello");
    assert_eq!(phone.called(Unhold), 1);
    // No second cancel, and no row, while the first one is out.
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
    assert!(phone.rows().is_empty());
    phone.refused(Unhold, "heldSendInProgress");
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 2);
    assert!(phone.rows().is_empty());
}

/// The computer came back while the hold had no answer: the message goes by itself, is drawn once,
/// and the copy another computer may have kept comes off hold.
#[test]
fn a_message_that_goes_itself_after_an_unanswered_hold_is_drawn_and_kept_once() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    assert_eq!(phone.ids(Hold), ["id-1"]);
    phone.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    let hold = phone.out.remove(0);
    phone.offline(false);
    phone.out.insert(0, hold);
    phone.lost(Hold);
    phone.wait(6_000.0);
    assert_eq!(phone.rows().len(), 1);
    assert_eq!(phone.called(Unhold), 0);
    phone.out.retain(|(_, method, _)| *method != Unhold);
    while phone.out.iter().any(|(_, method, _)| *method == Save) {
        phone.ok(Save);
    }
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1"]);
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
    assert_eq!(phone.rows().len(), 1);
}

/// The computer is typing the message when Remove asks, and then nothing answers any more.
#[test]
fn a_question_that_gets_no_answer_after_a_first_one_ends_too() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.press("editUnsent", "hello");
    phone.wait(2_000.0);
    phone.says_of_it(json!({ "sent": false, "waiting": true }));
    phone.wait(1_000.0);
    assert!(phone.boxed.is_empty());
    // The core has itself woken in time: until then nothing else happens in this chat.
    let wake = phone.core.next_wake_ms().expect("a timer");
    assert!(wake <= 2_000, "{wake}");
    phone.wait(wake as f64);
    assert_eq!(phone.boxed, ["hello"]);
}

/// A message that came back unsent is taken off the other computer, which answers with its words.
/// When that answer is lost, the words are in no list, no row and no box any more.
#[test]
fn a_returned_message_is_not_lost_with_the_answer_to_its_cancel() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.held = vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1,
        "sendRequestId": "id-1", "returned": "Not sent: the session is closed" })];
    phone.offline(false);
    assert_eq!(phone.called(Unhold), 1);
    // It did come off there; only the answer is gone.
    phone.held.clear();
    phone.lost(Unhold);
    phone.wait(6_000.0);
    assert_eq!(phone.boxed, ["hello"]);
}

/// The computer that holds messages is away, the chat's own computer is there: nothing in the chat
/// may say that the chat's computer can't be reached.
#[test]
fn a_holder_that_is_away_is_not_the_chats_computer() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.holder_away = true;
    phone.lost(Hold);
    phone.offline(false);
    phone.press("removeQueue", "hello");
    for _ in 0..6 {
        phone.wait(6_000.0);
    }
    let error = ghostex_gx_chat_core::session::unreachable_grace::visible_operation_error(
        phone.core.state(),
        phone.now_ms,
    );
    assert_eq!(error, None);
}

/// The same message is still on the other computer: it comes off there, and its words stand in the
/// chat box once, under the first id.
#[test]
fn a_returned_message_whose_cancel_never_arrived_is_taken_off_later() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.held = vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1,
        "sendRequestId": "id-1", "returned": "Not sent: the session is closed" })];
    phone.offline(false);
    phone.lost(Unhold);
    assert_eq!(phone.boxed, ["hello"]);
    phone.wait(6_000.0);
    // Its own computer cannot rule out delivery. Keep the original id on a retry.
    assert_eq!(phone.ids(Ask), ["id-1"]);
    phone.says_of_it(json!({ "sent": false, "waiting": false, "unknown": true }));
    assert_eq!(phone.called(Unhold), 2);
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    phone.held.clear();
    phone.wait(200_000.0);
    assert_eq!(phone.called(Unhold), 2);
    assert_eq!(phone.boxed, ["hello"]);
    phone.send("hello", "id-2");
    phone.ok(Save);
    assert_eq!(phone.ids(Send), ["id-1"]);
}

/// Another device of the user took the words first: here they stay out of the chat box.
#[test]
fn a_returned_message_another_device_took_is_not_given_back_here() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.held = vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1,
        "sendRequestId": "id-1", "returned": "Not sent: the session is closed" })];
    phone.offline(false);
    phone.held.clear();
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": false }),
        },
    );
    phone.wait(6_000.0);
    assert!(phone.boxed.is_empty());
}

/// Cancelled and sent again before the first hold answered: the copy that hold made is not needed
/// once the message is there.
#[test]
fn a_hold_that_answers_after_the_message_was_sent_again_comes_off_once_it_is_there() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.press("removeQueue", "hello");
    phone.offline(false);
    phone.send("hello", "id-2");
    let held = json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.ok(Save);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-1"]);
    assert_eq!(phone.called(Unhold), 0);
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
}

/// What is counted before the chat says that its computer can't be reached: its own silence, and
/// not that of the computer which holds messages.
#[test]
fn only_the_chats_own_computer_counts_as_away() {
    let run = |phone: &Phone| {
        phone
            .core
            .state()
            .core
            .unreachable_run
            .map(|run| run.failures)
    };
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.holder_away = true;
    phone.lost(Hold);
    assert_eq!(run(&phone), None, "its hold");
    phone.wait(6_000.0);
    assert_eq!(run(&phone), None, "its list");

    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.lost(Ask);
    assert_eq!(run(&phone), Some(1), "the chat's own computer");

    // On a phone, a computer that holds messages and does answer ends that run as little.
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.send("hello", "id-1");
    phone.lost(Save);
    let before = run(&phone);
    assert_eq!(before, Some(1), "its own call");
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    let held = json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.out.retain(|(_, method, _)| *method == Hold);
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    assert_eq!(run(&phone), before, "the holder's yes");
}

/// The hold of a cancelled message got no answer while the message was on its way again, and then
/// it is removed once more: the copy that hold may have made is still looked for.
#[test]
fn a_message_removed_twice_comes_off_the_computer_that_never_answered() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.press("removeQueue", "hello");
    phone.send("hello", "id-2");
    assert_eq!(phone.ids(Hold), ["id-1", "id-1"]);
    phone.lost(Hold);
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.not_sent(), ["hello"]);
    phone.press("removeQueue", "hello");
    phone.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
}

/// The parameters of the last question about a message.
fn asked_last(phone: &Phone) -> &Value {
    let mut calls = phone.calls.iter().rev();
    &calls
        .find(|(method, _)| *method == Ask)
        .expect("a question")
        .1
}

fn never_comes() -> Value {
    json!({ "sent": false, "waiting": false, "takenBack": true })
}

/// The computer refuses the first id from then on, so the edited words go as a new message, also
/// when they are the same ones.
#[test]
fn an_edited_message_goes_under_a_new_id_once_the_computer_refuses_the_first() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    assert!(
        asked_last(&phone).get("takeBack").is_none(),
        "nobody pressed anything"
    );
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.press("editUnsent", "hello");
    assert_eq!(asked_last(&phone)["takeBack"], true);
    phone.says_of_it(never_comes());
    assert_eq!(phone.boxed, ["hello"]);
    assert!(phone.toasts.is_empty());
    phone.send("hello", "id-2");
    phone.ok(Save);
    assert_eq!(phone.ids(Send).last(), Some(&"id-2"));
}

/// Pressed while the ordinary question was out: that one took nothing back.
#[test]
fn a_question_from_before_the_press_does_not_count_as_taking_back() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.press("removeQueue", "hello");
    assert_eq!(phone.called(Ask), 1);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    assert_eq!(phone.not_sent(), ["hello"], "not yet");
    assert_eq!(phone.called(Ask), 2);
    assert_eq!(asked_last(&phone)["takeBack"], true);
    phone.says_of_it(never_comes());
    assert!(phone.not_sent().is_empty());
    phone.wait(600_000.0);
    assert_eq!(phone.called(Ask), 2);
}

/// Removed without a connection: the computer hears it once it is back, and until it answered.
#[test]
fn a_message_removed_while_its_computer_was_away_is_taken_back_once_it_is_there() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.press("removeQueue", "hello");
    assert!(phone.not_sent().is_empty());
    assert_eq!(phone.called(Ask), 0);
    phone.offline(false);
    assert_eq!(phone.called(Ask), 1);
    assert_eq!(asked_last(&phone)["takeBack"], true);
    phone.lost(Ask);
    phone.wait(15_000.0);
    phone.says_of_it(json!({ "sent": false, "waiting": true }));
    phone.wait(1_000.0);
    assert_eq!(phone.called(Ask), 3);
    phone.says_of_it(never_comes());
    phone.wait(600_000.0);
    assert_eq!(phone.called(Ask), 3);
    assert!(phone.rows().is_empty());
}

/// Edited without a connection and sent again before the computer heard of it: now it is wanted.
#[test]
fn a_message_sent_again_is_not_taken_back_behind_its_back() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.press("editUnsent", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    phone.send("hello", "id-2");
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.not_sent(), ["hello"]);
    phone.offline(false);
    assert_eq!(phone.ids(Ask), ["id-1"]);
    assert!(asked_last(&phone).get("takeBack").is_none());
}

/// The computer took the message back and its answer got lost: the same words, sent again, are
/// refused under the first id and go under another one without anybody pressing anything.
#[test]
fn a_message_refused_because_it_was_taken_back_goes_again_as_a_new_one() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.offline(false);
    phone.says_of_it(json!({ "sent": false, "waiting": false }));
    phone.press("editUnsent", "hello");
    phone.lost(Ask);
    assert_eq!(phone.boxed, ["hello"]);
    phone.send("hello", "id-2");
    phone.ok(Save);
    phone.refused(Send, "sendTakenBack");
    let ids = phone.ids(Send);
    assert_eq!(ids[..2], ["id-1", "id-1"]);
    assert_eq!(ids.len(), 3);
    assert!(!ids[2].is_empty() && ids[2] != "id-1", "{ids:?}");
    phone.ok(Send);
    assert_eq!(phone.boxed, ["hello"], "nothing came back");
    assert!(phone.not_sent().is_empty());
    assert_eq!(phone.rows().len(), 1);
}

/// Another computer still had a copy of a removed message, which the chat's computer refused: its
/// words don't come back into the chat box.
#[test]
fn a_removed_message_that_comes_back_refused_stays_removed() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.press("removeQueue", "hello");
    phone.held = vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1,
        "sendRequestId": "id-1", "returned": "Not sent: You took this message back." })];
    phone.lost(Hold);
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    phone.held.clear();
    phone.wait(6_000.0);
    assert_eq!(phone.boxed, ["hello"], "only from the press");
}

/// Cancelled while its hold had no answer, then sent again unchanged and held: this time it is
/// wanted, so the first wish must not take it off hold.
#[test]
fn a_message_held_again_after_it_was_cancelled_stays_on_hold() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    phone.press("removeQueue", "hello");
    phone.lost(Hold);
    phone.send("hello", "id-2");
    assert_eq!(phone.ids(Hold), ["id-1", "id-1"]);
    let held = json!({ "id": "held-9", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    for _ in 0..3 {
        phone.wait(6_000.0);
    }
    assert_eq!(phone.called(Unhold), 0);
    assert_eq!(phone.rows().len(), 1);
}

/// The message went as a new one because its first id was taken back. A copy another computer still
/// has under the first id is refused and comes back: its words must not stand in the chat box beside
/// the message that was sent.
#[test]
fn a_copy_under_the_first_id_does_not_come_back_after_the_message_went_as_a_new_one() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    let hold = phone.out.remove(0);
    phone.offline(false);
    phone.out.insert(0, hold);
    // The other computer took it, but its answer is lost, so the message goes by itself.
    phone.lost(Hold);
    while phone.out.iter().any(|(_, method, _)| *method == Save) {
        phone.ok(Save);
    }
    phone.refused(Send, "sendTakenBack");
    phone.ok(Send);
    phone.held = vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1,
        "sendRequestId": "id-1", "returned": "Not sent: You took this message back." })];
    phone.wait(6_000.0);
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    assert!(phone.boxed.is_empty());
}

/// On hold, cancelled, and sent again unchanged. The other computer keeps one copy for both, so a
/// cancel whose answer is lost must not be repeated: it would take the wanted message away.
#[test]
fn a_cancel_that_got_lost_does_not_take_the_same_message_away_once_it_is_held_again() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    let held = json!({ "id": "held-9", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let yes = RpcOutcome::Ok {
        result: json!({ "held": held }),
    };
    phone.send("hello", "id-1");
    phone.answer(Hold, yes.clone());
    phone.press("removeQueue", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    phone.send("hello", "id-2");
    assert_eq!(phone.ids(Hold), ["id-1", "id-1"]);
    // The hold is answered first, and a list is read while the cancel is still out.
    phone.out.reverse();
    phone.answer(Hold, yes);
    phone.held = vec![held];
    phone.wait(6_000.0);
    assert_eq!(phone.rows().len(), 1);
    phone.lost(Unhold);
    for _ in 0..3 {
        phone.wait(6_000.0);
    }
    assert_eq!(phone.called(Unhold), 1);
    assert_eq!(phone.rows().len(), 1);
}

/// Edited while its computer was away, and the same words sent again, which another computer holds
/// now: its first id is wanted, so nobody asks the computer to refuse it.
#[test]
fn a_message_on_hold_again_is_not_taken_back_once_its_computer_is_there() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.press("editUnsent", "hello");
    phone.send("hello", "id-2");
    let held = json!({ "id": "held-9", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.wait(6_000.0);
    phone.offline(false);
    phone.wait(6_000.0);
    assert_eq!(phone.called(Ask), 0);
    assert_eq!(phone.rows().len(), 1);
}

/// Cancelled and sent again at once, and the hold overtakes the cancel: the other computer names its
/// old copy for the hold, then the cancel takes that copy away. The words must be somewhere.
#[test]
fn a_hold_that_overtakes_the_cancel_does_not_lose_the_message() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    let held = json!({ "id": "held-9", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let yes = RpcOutcome::Ok {
        result: json!({ "held": held }),
    };
    phone.send("hello", "id-1");
    phone.answer(Hold, yes.clone());
    phone.press("removeQueue", "hello");
    phone.send("hello", "id-2");
    phone.out.reverse();
    phone.answer(Hold, yes);
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    // The other computer has nothing any more.
    phone.held.clear();
    phone.wait(6_000.0);
    let held_again = phone.called(Hold) == 3 && phone.rows().len() == 1;
    let back_in_the_box = phone.boxed.len() == 2;
    assert!(held_again || back_in_the_box, "the message is nowhere");
}

/// The other way round: the cancel is answered first, and the hold still names the copy it took
/// off. The message goes on hold once more.
#[test]
fn a_hold_answered_with_a_copy_that_was_cancelled_is_made_again() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    let held =
        |id: &str| json!({ "id": id, "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let yes = |id: &str| RpcOutcome::Ok {
        result: json!({ "held": held(id) }),
    };
    phone.send("hello", "id-1");
    phone.answer(Hold, yes("held-9"));
    phone.press("removeQueue", "hello");
    phone.send("hello", "id-2");
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    phone.answer(Hold, yes("held-9"));
    assert_eq!(phone.ids(Hold), ["id-1", "id-1", "id-1"]);
    phone.answer(Hold, yes("held-10"));
    phone.held = vec![held("held-10")];
    for _ in 0..3 {
        phone.wait(6_000.0);
    }
    assert_eq!(phone.rows().len(), 1);
    assert_eq!(phone.called(Hold), 3);
    assert_eq!(phone.boxed, ["hello"], "only from the press");
}

/// A list the other computer read before the cancel, and that comes after it.
#[test]
fn a_cancelled_message_does_not_show_again_from_an_older_list() {
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    let held = json!({ "id": "held-9", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.send("hello", "id-1");
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.wait(6_000.0);
    assert_eq!(phone.rows().len(), 1);
    phone.press("removeQueue", "hello");
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    phone.wait(6_000.0);
    assert!(phone.rows().is_empty());
    assert_eq!(phone.called(Unhold), 1);
}

/// Cancelled while the call that asks for its hold is still out, and the list shows it before that
/// call ends: it comes off hold, and does not stand in the chat as a waiting message again.
#[test]
fn a_message_cancelled_during_its_hold_comes_off_the_list() {
    let held = |id: &str, text: &str, send_id: &str| json!({ "id": id, "text": text, "heldAtMs": 1, "sendRequestId": send_id });
    let mut phone = Phone::new(Some(WITH_HOLDER_MS));
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.held = vec![held("held-1", "message 0", "id-0")];
    phone.send("message 0", "id-0");
    let result = json!({ "held": held("held-1", "message 0", "id-0") });
    phone.answer(Hold, RpcOutcome::Ok { result });
    phone.send("hello", "id-1");
    phone.press("removeQueue", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    phone.held.push(held("held-2", "hello", "id-1"));
    phone.wait(6_000.0);
    assert_eq!(phone.called(Unhold), 1);
    assert_eq!(phone.rows().len(), 1);
    phone.lost(Hold);
    phone.held.pop();
    let result = json!({ "cancelled": true, "text": "hello" });
    phone.answer(Unhold, RpcOutcome::Ok { result });
    phone.wait(6_000.0);
    assert_eq!(phone.rows().len(), 1);
    assert_eq!((phone.called(Unhold), phone.boxed.len()), (1, 1));
    assert!(phone.toasts.is_empty(), "{:?}", phone.toasts);
}

/// "It stays here until you press Retry, and is paused there then": also after the app was closed.
#[test]
fn a_stashed_message_that_was_not_sent_stays_paused_after_the_app_was_closed() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.stash("hello", "id-1");
    phone.offline(true);
    phone.lost(Save);
    phone.wait(ALONE_MS);
    assert_eq!(phone.not_sent(), ["hello"]);
    assert!(phone.says().contains("is paused there then"));
    let (key, record) = phone.record.clone().expect("the device keeps it");
    let mut again = Phone::new(Some(ALONE_MS));
    again.drive(Event::StorageLoaded {
        key,
        value: Some(record),
    });
    assert_eq!(again.not_sent(), ["hello"]);
    again.press("retryQueue", "hello");
    let (method, params) = again.calls.last().expect("it goes again");
    assert_eq!(*method, Queue);
    assert_eq!(params["paused"], true, "{params}");
}

/// Ghostex on the computer was restarted while it stored the message and can't tell what became of
/// it, so a Retry goes under a new id: still paused.
#[test]
fn a_stashed_message_nobody_can_tell_about_stays_paused_on_retry() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.stash("hello", "id-1");
    phone.ok(Save);
    phone.refused(Queue, "sendOutcomeUnknown");
    assert_eq!(phone.not_sent(), ["hello"]);
    phone.press("retryQueue", "hello");
    let (method, params) = phone.calls.last().expect("it goes again");
    assert_eq!(*method, Queue);
    assert_ne!(params["sendRequestId"], "id-1");
    assert_eq!(params["paused"], true, "{params}");
}

/// The list still shows the computer as there when the connection is gone: the chat never counts it
/// as offline, and the message waits for its own next try, 15 s apart by now.
#[test]
fn a_waiting_message_goes_as_soon_as_the_computer_answers() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.lost(Send);
    for step in [
        2_000.0, 2_000.0, 2_000.0, 2_000.0, 2_000.0, 4_000.0, 8_000.0,
    ] {
        phone.wait(step);
        phone.lost(Send);
    }
    let tried = phone.called(Send);
    phone.wait(1_000.0);
    assert_eq!(phone.called(Send), tried, "it waits for its next try");
    phone.answers();
    assert_eq!(phone.called(Send), tried + 1, "it goes at once");
    // No second copy while that call is out.
    phone.wait(100.0);
    phone.answers();
    assert_eq!(phone.called(Send), tried + 1);
    phone.ok(Send);
    phone.wait(20_000.0);
    phone.answers();
    assert_eq!(phone.called(Send), tried + 1, "it arrived");
    assert!(phone.ids(Send).iter().all(|id| *id == "id-1"));
}

/// Its call was still out over the old connection when the new one was there, and broke off after.
#[test]
fn a_call_that_breaks_off_after_the_computer_answered_goes_again_at_once() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.wait(3_000.0);
    phone.answers();
    assert_eq!(phone.called(Send), 1, "its call is still out");
    phone.wait(100.0);
    phone.lost(Send);
    phone.wait(0.0);
    assert_eq!(phone.ids(Send), ["id-1", "id-1"]);
    // One sign is good for one try: after that the usual steps.
    phone.lost(Send);
    phone.wait(1_900.0);
    assert_eq!(phone.called(Send), 2);
    phone.wait(100.0);
    assert_eq!(phone.called(Send), 3);
}

/// The sign came during the message before, which arrived: the next one has none of its own.
#[test]
fn a_message_keeps_its_steps_when_the_computer_answered_during_the_one_before() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.answers();
    // Pictures only: its calls are not timed like those of a message with words.
    let pictures: UserAction = serde_json::from_value(json!({ "type": "send", "text": "",
        "imagePaths": ["/tmp/p.png"], "sendRequestId": "id-2",
        "draftVersion": { "draftId": "draft-id-2", "revision": 1 } }))
    .expect("the action parses");
    phone.drive(Event::Action(Box::new(pictures)));
    phone.ok(Send);
    assert_eq!(phone.called(Save), 2);
    phone.lost(Save);
    phone.wait(1_900.0);
    assert_eq!(phone.called(Save), 2, "it waits for its own next try");
    phone.wait(100.0);
    assert_eq!(phone.called(Save), 3);
}

/// The connection was there for a moment and is gone again: the short steps begin anew.
#[test]
fn a_try_that_fails_after_the_computer_answered_is_soon_followed_by_the_next() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.lost(Send);
    for step in [2_000.0, 2_000.0, 2_000.0, 2_000.0, 2_000.0, 4_000.0] {
        phone.wait(step);
        phone.lost(Send);
    }
    phone.answers();
    phone.lost(Send);
    let tried = phone.called(Send);
    phone.wait(2_000.0);
    assert_eq!(phone.called(Send), tried + 1);
}

/// A sign lets nothing go that waits for the person: "Not sent" stays until Retry.
#[test]
fn a_message_that_was_not_sent_stays_when_the_computer_answers() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    let tried = phone.called(Send);
    phone.answers();
    phone.wait(1_000.0);
    assert_eq!(phone.called(Send), tried);
    assert_eq!(phone.not_sent(), ["hello"]);
}

/// The desktop holds messages on its own Ghostex and tries by its own steps, as before.
#[test]
fn a_host_that_holds_messages_itself_is_not_hurried() {
    let mut phone = Phone::new(None);
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.refused(Send, "serverStarting");
    let tried = phone.called(Send);
    phone.answers();
    assert_eq!(phone.called(Send), tried);
    phone.wait(2_000.0);
    assert_eq!(phone.called(Send), tried + 1);
}

/// The user, on the phone keeping a message while its computer is offline: "Keep it on the phone".
#[test]
fn a_message_nothing_else_can_hold_waits_on_the_phone_and_goes_once() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    assert_eq!(
        phone.kept(),
        ["hello"],
        "at once, while the others are asked"
    );
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.kept(), ["hello"]);
    assert!(phone.not_sent().is_empty());
    assert!(phone.boxed.is_empty());
    phone.wait(3_600_000.0);
    assert_eq!(phone.called(Send), 0);
    phone.offline(false);
    assert_eq!(phone.ids(Send), ["id-1"]);
    phone.ok(Send);
    phone.offline(true);
    phone.offline(false);
    phone.wait(120_000.0);
    assert_eq!(phone.ids(Send), ["id-1"]);
    assert!(phone.kept().is_empty());
    assert!(phone.record.is_none(), "it is delivered");
}

#[test]
fn kept_messages_go_in_the_order_they_were_sent_ahead_of_a_new_one() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("message 0", "id-0");
    phone.refused(Hold, "noHoldComputer");
    phone.wait(1_000.0);
    phone.send("message 1", "id-1");
    assert_eq!(phone.called(Hold), 1, "behind one that is kept here");
    assert_eq!(phone.kept(), ["message 0", "message 1"]);
    phone.offline(false);
    phone.send("message 2", "id-2");
    phone.ok(Send);
    phone.ok(Send);
    phone.ok(Save);
    phone.ok(Send);
    assert_eq!(phone.ids(Send), ["id-0", "id-1", "id-2"]);
}

/// The first of two gets no answer although the computer counts as there: the second stays behind
/// it, also while another computer is asked to hold the first.
#[test]
fn a_kept_message_does_not_go_past_one_that_failed_again() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("message 0", "id-0");
    phone.refused(Hold, "noHoldComputer");
    phone.wait(1_000.0);
    phone.send("message 1", "id-1");
    phone.offline(false);
    for _ in 0..90 {
        phone.lose_all();
        phone.wait(1_000.0);
    }
    let tried = phone.ids(Send);
    assert!(tried.len() > 1 && tried.iter().all(|id| *id == "id-0"));
    for _ in 0..90 {
        match phone.out.first().map(|(_, method, _)| method.clone()) {
            None => phone.wait(1_000.0),
            Some(Hold) => phone.refused(Hold, "noHoldComputer"),
            Some(method) => phone.ok(method),
        }
    }
    assert_eq!(phone.ids(Send).last(), Some(&"id-1"));
    assert_eq!(
        phone.ids(Send).iter().filter(|id| **id == "id-1").count(),
        1
    );
    assert!(phone.kept().is_empty() && phone.not_sent().is_empty());
}

/// The computer is gone again for a moment, long after one is kept: a new message does not pass it.
#[test]
fn a_new_message_does_not_go_ahead_of_a_kept_one() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("message 0", "id-0");
    phone.refused(Hold, "noHoldComputer");
    let mut again = phone.reopened(true);
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.tell();
    again.send("message 1", "id-1");
    assert_eq!(again.called(Send) + again.called(Save), 0);
    again.offline(false);
    again.ok(Send);
    assert_eq!(again.ids(Send), ["id-0", "id-1"]);
}

#[test]
fn a_kept_message_survives_closing_the_app() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"]);
    again.offline(false);
    again.wait(60_000.0);
    assert_eq!(
        again.called(Send),
        0,
        "not before the computer is known to take it once"
    );
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.tell();
    assert_eq!(again.ids(Send), ["id-1"]);
    again.ok(Send);
    assert!(again.kept().is_empty() && again.not_sent().is_empty());
}

/// Sent without a connection, and the app is closed while it still tries.
#[test]
fn a_message_that_still_tries_survives_closing_the_app() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.lost(Send);
    phone.offline(true);
    phone.wait(5_000.0);
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"]);
    assert!(again.boxed.is_empty());
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.offline(false);
    assert_eq!(again.ids(Send), ["id-1"]);
}

/// Its call left and the answer was lost: under the same id the computer takes it once.
#[test]
fn a_kept_message_that_may_have_arrived_goes_under_its_first_id() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    phone.wait(ALONE_MS);
    phone.out.retain(|(_, method, _)| *method == Hold);
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.kept(), ["hello"]);
    phone.offline(false);
    assert_eq!(phone.ids(Send), ["id-1", "id-1"]);
    phone.ok(Send);
    assert_eq!(phone.rows().len(), 1);
    assert!(phone.kept().is_empty() && phone.not_sent().is_empty());
}

#[test]
fn cancel_gives_a_kept_message_back_and_it_never_goes() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.press("removeQueue", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    assert!(phone.rows().is_empty());
    phone.offline(false);
    phone.says_of_it(never_comes());
    phone.wait(120_000.0);
    assert_eq!(phone.called(Send), 0);
    phone.takes_back("hello");
    assert!(phone.record.is_none());
}

/// The phone counts the computer as there, but no call gets through: tried again and again, never
/// without a pause, and Cancel ends it also while the computer is asked whether it has it.
#[test]
fn a_kept_message_is_tried_with_pauses_until_it_is_cancelled() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    for _ in 0..600 {
        phone.lose_all();
        phone.wait(1_000.0);
    }
    let tried = phone.called(Send);
    assert!((20..120).contains(&tried), "{tried} tries in ten minutes");
    for _ in 0..200 {
        if phone.kept() == ["hello"] {
            break;
        }
        phone.lose_all();
        phone.wait(1_000.0);
    }
    assert_eq!(phone.kept(), ["hello"]);
    let tried = phone.called(Send);
    phone.press("removeQueue", "hello");
    phone.wait(4_000.0);
    phone.wait(60_000.0);
    assert_eq!(phone.boxed, ["hello"]);
    assert_eq!(phone.called(Send), tried);
}

#[test]
fn after_a_day_a_kept_message_is_the_chat_boxs_again() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("message 0", "id-0");
    phone.refused(Hold, "noHoldComputer");
    phone.wait(1_000.0);
    phone.send("message 1", "id-1");
    phone.wait(3_600_000.0);
    phone.send("message 2", "id-2");
    phone.wait(22.5 * 3_600_000.0);
    assert_eq!(phone.kept(), ["message 0", "message 1", "message 2"]);
    phone.wait(3_600_000.0);
    assert_eq!(phone.boxed, ["message 0", "message 1"], "in their order");
    assert_eq!(phone.kept(), ["message 2"]);
    phone.offline(false);
    assert_eq!(phone.ids(Send), ["id-2"]);
}

/// The computer turns out to run a Ghostex from before the send ledger: the person decides.
#[test]
fn a_computer_that_can_not_take_a_message_once_gets_none_by_itself() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.computer.keeps_sends = false;
    phone.computer.send_wait_ms = None;
    phone.offline(false);
    phone.wait(120_000.0);
    assert_eq!(phone.called(Send), 0);
    assert_eq!(phone.not_sent(), ["hello"]);
}

#[test]
fn another_computer_that_can_hold_a_message_stays_the_first_choice() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    let held = json!({ "id": "held-7", "text": "hello", "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    assert!(phone.record.is_none(), "it is there, not here");
    phone.offline(false);
    phone.wait(60_000.0);
    assert_eq!(phone.called(Send), 0);
}

/// Two messages are given up on one after the other while the phone counts the computer as there:
/// the second one does not go while the first is kept.
#[test]
fn a_message_that_was_refused_everywhere_waits_behind_a_kept_one() {
    let mut phone = Phone::keeping();
    phone.send("message 0", "id-0");
    phone.send("message 1", "id-1");
    phone.ok(Save);
    let mut story = Vec::new();
    for second in 0..400 {
        phone.lose_all();
        let now = format!(
            "{} kept, {} holds, {:?}",
            phone.kept().len(),
            phone.called(Hold),
            phone.rows()
        );
        if story.last().is_none_or(|(_, last)| *last != now) {
            story.push((second, now));
        }
        // Rows say the same while another computer is still asked to hold them.
        if phone.out.is_empty() && phone.kept().len() == 2 {
            break;
        }
        phone.wait(1_000.0);
    }
    assert_eq!(phone.kept(), ["message 0", "message 1"], "{story:#?}");
    let before = phone.ids(Send).len();
    phone.computer.answered_at_ms = Some(phone.now_ms);
    phone.tell();
    phone.ok(Send);
    phone.ok(Send);
    assert_eq!(phone.ids(Send)[before..], ["id-0", "id-1"]);
    assert!(phone.kept().is_empty());
}

/// Nothing is known yet of what the computer can do, so the kept one can't go: a new one waits too.
#[test]
fn a_new_message_waits_with_the_kept_one_until_the_computer_is_known() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("message 0", "id-0");
    phone.refused(Hold, "noHoldComputer");
    let mut again = phone.reopened(false);
    again.send("message 1", "id-1");
    assert_eq!(again.called(Send) + again.called(Save), 0);
    assert_eq!(again.kept(), ["message 0", "message 1"]);
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.tell();
    again.ok(Send);
    assert_eq!(again.ids(Send), ["id-0", "id-1"]);
}

/// The chat's stored copy still has the message as sent; it is read before or after the record.
#[test]
fn a_kept_message_is_drawn_once_after_the_app_was_closed() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.lost(Send);
    phone.offline(true);
    phone.wait(5_000.0);
    let stored = phone.chat_copy();
    let mut again = phone.reopened(true);
    again.drive(Event::RetainedSnapshotLoaded {
        value: Some(stored),
    });
    let rows = again.rows();
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(again.kept(), ["hello"]);
}

/// A stashed message waits on the phone like any other, and is still paused at the computer.
#[test]
fn a_stashed_message_that_is_kept_stays_paused() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.stash("hello", "id-1");
    assert_eq!(phone.called(Hold), 0, "that one would give it to the agent");
    assert_eq!(phone.kept(), ["hello"]);
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"]);
    for phone in [&mut phone, &mut again] {
        phone.computer.send_wait_ms = Some(ALONE_MS);
        phone.offline(false);
        let (method, params) = phone.calls.last().expect("it goes");
        assert_eq!(*method, Queue);
        assert_eq!(params["sendRequestId"], "id-1");
        assert_eq!(params["paused"], true, "{params}");
    }
}

/// The app is closed while a stashed message still tries.
#[test]
fn a_stashed_message_that_still_tries_survives_closing_the_app() {
    let mut phone = Phone::keeping();
    phone.stash("hello", "id-1");
    phone.lost(Save);
    phone.wait(5_000.0);
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"]);
    assert!(again.boxed.is_empty());
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.offline(false);
    let (method, params) = again.calls.last().expect("it goes");
    assert_eq!(*method, Queue);
    assert_eq!(params["paused"], true, "{params}");
}

/// The phone lets go of a kept message only once the computer has taken it.
#[test]
fn a_kept_message_stays_on_the_record_until_the_computer_has_taken_it() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.offline(false);
    assert_eq!(phone.ids(Send), ["id-1"]);
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"], "closed while its call is out");
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.offline(false);
    assert_eq!(again.ids(Send), ["id-1"]);
    phone.ok(Send);
    assert!(phone.record.is_none());
}

impl Phone {
    /// Opened again with the computer there, and known to take a message once.
    fn reopened_there(&self) -> Self {
        let mut again = self.reopened(false);
        again.computer.send_wait_ms = Some(ALONE_MS);
        again.tell();
        again
    }

    /// Sent with an Unsend of five seconds.
    fn send_with_unsend(&mut self, text: &str, id: &str) {
        let action: UserAction = serde_json::from_value(json!({ "type": "send", "text": text,
            "sendRequestId": id, "unsendMs": 5_000,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } }))
        .expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    fn act(&mut self, action: Value) {
        let action: UserAction = serde_json::from_value(action).expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    /// Every call that is out gets through.
    fn all_ok(&mut self) {
        for (request_id, _, _) in std::mem::take(&mut self.out) {
            let result = json!({ "held": true });
            let outcome = Box::new(RpcOutcome::Ok { result });
            self.drive(Event::RpcSettled {
                request_id,
                outcome,
            });
        }
    }

    /// "hello" was cancelled while its computer was away, and is back in the chat box.
    fn cancelled() -> Self {
        let mut phone = Self::keeping();
        phone.away_for_long();
        phone.send("hello", "id-1");
        phone.refused(Hold, "noHoldComputer");
        phone.press("removeQueue", "hello");
        phone
    }
}

/// The app is closed right after Enter, before the first call was answered. The computer is asked
/// first, and it never got the message.
#[test]
fn a_message_closed_on_during_its_first_try_goes_by_itself() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    assert_eq!(phone.called(Send), 1);
    let mut again = phone.reopened_there();
    assert!(again.kept().is_empty(), "it may well have arrived");
    again.wait(1_000.0);
    assert_eq!(asked_last(&again)["sendRequestId"], "id-1");
    assert_eq!(again.called(Send), 0);
    again.says_of_it(json!({ "waiting": false, "sent": false }));
    assert_eq!(again.ids(Send), ["id-1"]);
    again.ok(Send);
    assert!(again.boxed.is_empty() && again.kept().is_empty() && again.not_sent().is_empty());
    assert!(again.record.is_none());
}

#[test]
fn a_message_closed_on_that_did_arrive_is_not_sent_again() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    let mut again = phone.reopened_there();
    again.wait(1_000.0);
    again.says_of_it(json!({ "waiting": false, "sent": true }));
    again.wait(120_000.0);
    assert_eq!(again.called(Send), 0);
    assert!(again.boxed.is_empty() && again.kept().is_empty());
    assert!(again.record.is_none());
}

/// The app is closed during the first try, and the computer is away when it is opened again.
#[test]
fn a_message_closed_on_waits_visibly_while_its_computer_is_away() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"]);
    assert!(again.boxed.is_empty());
    let mut third = again.reopened(true);
    assert_eq!(third.kept(), ["hello"]);
    third.computer.send_wait_ms = Some(ALONE_MS);
    third.offline(false);
    assert_eq!(third.ids(Send), ["id-1"]);
    third.ok(Send);
    assert!(third.record.is_none() && third.boxed.is_empty());
}

/// The app is closed while the message can still be unsent, without a connection.
#[test]
fn a_message_closed_on_during_its_unsend_goes_by_itself() {
    let mut phone = Phone::keeping();
    phone.offline(true);
    phone.send_with_unsend("hello", "id-1");
    assert_eq!(phone.called(Send), 0);
    let mut again = phone.reopened(true);
    assert_eq!(again.kept(), ["hello"]);
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.offline(false);
    assert_eq!(again.ids(Send), ["id-1"]);
    assert!(again.boxed.is_empty());
}

/// A new message right after the start does not pass the one the app was closed on.
#[test]
fn a_message_closed_on_goes_ahead_of_a_new_one() {
    let mut phone = Phone::keeping();
    phone.send("message 0", "id-0");
    phone.ok(Save);
    let mut again = phone.reopened_there();
    again.send("message 1", "id-1");
    for _ in 0..4 {
        let (_, method, _) = again.out.first().cloned().expect("a call is out");
        again.ok(method);
        if again.called(Send) == 2 {
            break;
        }
    }
    assert_eq!(again.ids(Send), ["id-0", "id-1"]);
}

/// A computer from before these questions can't say whether it has the message: it most likely has,
/// so nothing goes again, as before.
#[test]
fn a_message_closed_on_does_not_go_again_to_an_older_computer() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    let mut again = phone.reopened(false);
    again.wait(1_000.0);
    again.refused(Ask, "unknownMethod");
    again.wait(120_000.0);
    assert_eq!(again.called(Send), 0);
    assert!(again.boxed.is_empty() && again.kept().is_empty());
}

/// Every opening of the chat tries a kept message once while the computer is not known to be away
/// yet. None of these tries starts its day anew, or puts it behind a later one.
#[test]
fn a_kept_message_that_queues_keeps_its_time_over_failed_tries() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.stash("message 0", "id-0");
    phone.wait(1_000.0);
    phone.stash("message 1", "id-1");
    for _ in 0..4 {
        phone.wait(5.0 * 3_600_000.0);
        phone.offline(false);
        phone.lose_all();
        phone.offline(true);
        phone.wait(ALONE_MS);
        phone.lose_all();
        assert_eq!(phone.kept(), ["message 0", "message 1"]);
    }
    phone.wait(4.0 * 3_600_000.0);
    assert!(phone.kept().is_empty(), "a day after it was sent");
    assert_eq!(phone.boxed.len(), 2);
}

/// Another computer counts a day of its own from when it is asked, so it gets no older message.
#[test]
fn a_message_kept_for_a_while_is_not_handed_to_another_computer() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.wait(3_600_000.0);
    phone.offline(false);
    phone.offline(true);
    phone.wait(ALONE_MS);
    phone.lose_all();
    assert_eq!(phone.called(Hold), 1);
    assert_eq!(phone.kept(), ["hello"]);
}

/// Another computer holds the first message, and nobody could be asked about the second before the
/// connection was back: the other computer sends the first now, and the second goes after it.
#[test]
fn a_message_goes_after_the_ones_another_computer_holds() {
    let first =
        || vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    let behind = || {
        let mut phone = Phone::keeping();
        phone.away_for_long();
        phone.send("hello", "id-1");
        phone.held = first();
        phone.answer(
            Hold,
            RpcOutcome::Ok {
                result: json!({ "held": first()[0] }),
            },
        );
        phone.send("second", "id-2");
        assert_eq!(phone.ids(Hold), ["id-1", "id-2"]);
        phone.offline(false);
        phone.lost(Hold);
        assert_eq!(phone.kept(), ["hello", "second"]);
        phone
    };
    let mut phone = behind();
    phone.wait(20_000.0);
    assert_eq!(phone.called(Send), 0);
    phone.held.clear();
    phone.wait(5_000.0);
    assert_eq!(phone.ids(Send), ["id-2"]);
    // The other computer is out of reach itself, and may be for hours.
    let mut phone = behind();
    phone.holder_away = true;
    for _ in 0..7 {
        phone.wait(5_000.0);
    }
    assert_eq!(phone.ids(Send), ["id-2"]);
}

/// The other computer gave the message to the agent a moment before Cancel, and the phone's list did
/// not know yet: the chat's computer is asked, and the person hears that it was too late.
#[test]
fn a_cancel_after_another_computer_sent_the_message_says_so() {
    let held =
        || json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let taken_back = |there: bool| {
        let mut phone = Phone::keeping();
        phone.away_for_long();
        phone.send("hello", "id-1");
        phone.held = vec![held()];
        phone.answer(
            Hold,
            RpcOutcome::Ok {
                result: json!({ "held": held() }),
            },
        );
        if there {
            phone.offline(false);
        }
        phone.press("removeQueue", "hello");
        assert_eq!(phone.boxed, ["hello"]);
        phone.held.clear();
        phone.answer(
            Unhold,
            RpcOutcome::Ok {
                result: json!({ "cancelled": false }),
            },
        );
        phone
    };
    let mut phone = taken_back(true);
    assert!(phone.toasts.is_empty());
    assert_eq!(asked_last(&phone)["takeBack"], true);
    phone.says_of_it(json!({ "waiting": false, "sent": true }));
    assert_eq!(
        phone.toasts,
        ["Too late: Windows PC already has this message."]
    );
    // Nobody can be asked yet: it is said at once, and the computer refuses the message later on.
    let mut phone = taken_back(false);
    assert_eq!(
        phone.toasts,
        ["Couldn't ask Windows PC. The agent may already have this message."]
    );
    phone.offline(false);
    assert_eq!(asked_last(&phone)["takeBack"], true);
    phone.says_of_it(json!({ "waiting": false, "sent": false, "takenBack": true }));
    assert_eq!(phone.toasts.len(), 1);
}

/// Another computer holds the first message and can't reach the chat's computer itself, while the
/// phone can: a new message does not wait for that one for hours.
#[test]
fn a_new_message_waits_only_a_moment_for_the_ones_another_computer_holds() {
    let held =
        || json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.held = vec![held()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held() }),
        },
    );
    phone.offline(false);
    for _ in 0..8 {
        phone.wait(5_000.0);
    }
    phone.send("second", "id-2");
    phone.ok(Save);
    assert_eq!(phone.ids(Send), ["id-2"]);
    assert_eq!(phone.called(Hold), 1);
}

/// The app was suspended for more than a day with the call out. The computer may have taken it then
/// and have forgotten its id since.
#[test]
fn a_call_from_the_day_before_is_not_made_again() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    assert_eq!(phone.called(Send), 1);
    phone.now_ms += 26.0 * 3_600_000.0;
    phone.lost(Send);
    phone.wait(1_000.0);
    assert_eq!(phone.called(Send), 1);
    phone.says_of_it(json!({ "waiting": false, "sent": false, "takenBack": true }));
    assert_eq!(phone.boxed, ["hello"]);
}

/// The chat's computer made its own copy for the time of the Unsend and fell asleep: Cancel has it
/// dropped there, without a word unless it was too late.
#[test]
fn a_cancelled_message_is_refused_by_its_computer_later() {
    let too_late = "Too late: Windows PC already has this message.";
    for (answer, told) in [
        (
            json!({ "waiting": false, "sent": false, "takenBack": true }),
            None,
        ),
        (json!({ "waiting": false, "sent": false }), None),
        (json!({ "waiting": false, "sent": true }), Some(too_late)),
    ] {
        let mut phone = Phone::keeping();
        phone.away_for_long();
        phone.send("hello", "id-1");
        phone.refused(Hold, "noHoldComputer");
        phone.press("removeQueue", "hello");
        assert_eq!(phone.boxed, ["hello"]);
        assert!(phone.toasts.is_empty());
        assert_eq!(phone.called(Ask), 0);
        phone.offline(false);
        assert_eq!(asked_last(&phone)["takeBack"], true);
        phone.says_of_it(answer);
        assert_eq!(phone.toasts, Vec::from_iter(told));
        phone.wait(300_000.0);
        assert_eq!((phone.called(Ask), phone.called(Send)), (1, 0));
    }
}

/// Opened again, the chat does not know yet what another computer holds: a message kept here waits
/// for that list, and behind what is on it, but not for long.
#[test]
fn a_kept_message_waits_for_the_list_of_another_computer() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("second", "id-2");
    phone.refused(Hold, "noHoldComputer");
    let there = |again: &mut Phone| {
        again.computer.send_wait_ms = Some(ALONE_MS);
        again.offline(false);
    };
    let mut again = phone.reopened(true);
    there(&mut again);
    assert_eq!(again.ids(Send), ["id-2"], "nothing is held");

    let beside_a_holder = |away: bool| beside_a_holder(&phone, away);
    let mut again = beside_a_holder(false);
    there(&mut again);
    assert_eq!(again.called(Send), 0);
    again.held.clear();
    again.wait(6_000.0);
    assert_eq!(again.ids(Send), ["id-2"]);

    let mut again = beside_a_holder(true);
    there(&mut again);
    again.wait(20_000.0);
    assert_eq!(again.called(Send), 0);
    // Another message doesn't make the first one wait longer.
    again.send("message 1", "id-3");
    again.wait(11_000.0);
    assert_eq!(again.ids(Send), ["id-2"]);

    // Asked before the record was read, that computer gave no answer: it is asked again.
    let (key, record) = phone.record.clone().expect("the device keeps it");
    let mut again = Phone::untold(Some(ALONE_MS));
    again.now_ms = phone.now_ms + 5_000.0;
    again.computer.keeps_sends = true;
    again.holder_away = true;
    again.tell();
    again.drive(Event::StorageLoaded {
        key,
        value: Some(record),
    });
    again.wait(100.0);
    assert_eq!(again.called(Send), 0);
    again.holder_away = false;
    again.wait(6_000.0);
    assert_eq!(again.ids(Send), ["id-2"]);
}

/// The app closes and opens again, with another computer that holds "hello".
fn beside_a_holder(phone: &Phone, away: bool) -> Phone {
    let (key, record) = phone.record.clone().expect("the device keeps it");
    let mut again = Phone::untold(None);
    again.now_ms = phone.now_ms + 5_000.0;
    again.computer.keeps_sends = true;
    again.holder_away = away;
    again.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    again.offline(true);
    again.drive(Event::StorageLoaded {
        key,
        value: Some(record),
    });
    again
}

/// The list is asked for on a connection that is gone. Without a second question the messages here
/// waited out their 30 s and went past the ones the other computer was just sending.
#[test]
fn a_list_that_gets_no_answer_is_asked_for_again() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("second", "id-2");
    phone.refused(Hold, "noHoldComputer");
    let mut again = beside_a_holder(&phone, false);
    let more =
        json!({ "id": "held-8", "text": "message 1", "heldAtMs": 2, "sendRequestId": "id-3" });
    again.held.push(more);
    again.list_hangs = true;
    again.computer.send_wait_ms = Some(ALONE_MS);
    again.offline(false);
    again.wait(9_000.0);
    assert_eq!(again.lists.len(), 1);
    again.wait(2_000.0);
    assert_eq!(again.lists.len(), 2, "asked again");

    again.list_hangs = false;
    let both = again.held.clone();
    again.held.remove(0);
    again.wait(11_000.0);
    assert_eq!(again.kept(), ["message 1", "second"]);
    // The first questions are answered after all: that is old, and the next one is asked as ever.
    again.wait(6_000.0);
    again.late_lists(&both);
    assert_eq!(again.kept(), ["message 1", "second"]);
    // The 30 s count from the one that went.
    again.wait(17_000.0);
    assert_eq!(again.called(Send), 0);
    again.held.clear();
    again.wait(6_000.0);
    assert_eq!(again.ids(Send), ["id-2"]);
}

/// A list from before the message was on it comes after the other computer took the message.
#[test]
fn an_older_list_does_not_hide_a_message_that_was_just_held() {
    let mut phone = Phone::untold(Some(WITH_HOLDER_MS));
    phone.list_hangs = true;
    phone.tell();
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    let held = json!({ "id": "held-1", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let result = json!({ "held": held });
    phone.answer(Hold, RpcOutcome::Ok { result });
    assert_eq!(phone.lists.len(), 1);
    phone.late_lists(&[]);
    assert_eq!(phone.kept(), ["hello"]);
    phone.list_hangs = false;
    phone.held = vec![held];
    phone.wait(6_000.0);
    assert_eq!(phone.kept(), ["hello"]);
    phone.held.clear();
    phone.wait(6_000.0);
    assert!(phone.kept().is_empty());
}

/// Cancelled while another computer was asked to hold it, and its own computer says that it has the
/// message. That the other one doesn't hold it any more is no second news.
#[test]
fn too_late_is_said_once() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.press("removeQueue", "hello");
    let hold = phone.out.remove(0);
    assert_eq!(hold.1, Hold);
    phone.offline(false);
    phone.says_of_it(json!({ "waiting": false, "sent": true }));
    assert_eq!(phone.toasts.len(), 1);
    phone.out.insert(0, hold);
    let held = json!({ "id": "held-1", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let result = json!({ "held": held });
    phone.answer(Hold, RpcOutcome::Ok { result });
    let result = json!({ "cancelled": false });
    phone.answer(Unhold, RpcOutcome::Ok { result });
    while !phone.out.is_empty() {
        phone.says_of_it(json!({ "waiting": false, "sent": true }));
    }
    assert_eq!(phone.toasts.len(), 1, "{:?}", phone.toasts);
}

/// Closed while another computer is asked to hold the message, which then does: Cancel takes it off
/// there once its list can be read.
#[test]
fn a_cancel_reaches_the_computer_that_was_asked_before_the_app_closed() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    assert_eq!(phone.called(Hold), 1);
    let mut again = phone.reopened(true);
    again.holder_away = true;
    again.wait(6_000.0);
    assert_eq!(again.kept(), ["hello"]);
    again.press("removeQueue", "hello");
    assert_eq!(again.boxed, ["hello"]);
    again.holder_away = false;
    again.held =
        vec![json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" })];
    again.wait(6_000.0);
    assert_eq!(again.called(Unhold), 1);
}

/// The words of a message that goes back to the chat box stay on the record until the draft that
/// holds them is written.
#[test]
fn words_on_their_way_to_the_chat_box_survive_closing_the_app() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.press("removeQueue", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    let mut again = phone.reopened(true);
    assert_eq!(again.boxed, ["hello"]);
    assert!(again.kept().is_empty());
    for phone in [&mut phone, &mut again] {
        phone.takes_back("hello");
        // What is left is only for the computer, which has not heard of it yet.
        let (_, record) = phone.record.clone().expect("it is still to be refused");
        assert!(
            record.contains("id-1") && !record.contains("hello"),
            "{record}"
        );
    }
}

/// Cancelled while the computer slept with its own copy, and the app is closed: opened again, the
/// chat still has it refused, and says when that is too late.
#[test]
fn a_cancelled_message_is_refused_also_after_the_app_was_closed() {
    let too_late = "Too late: Windows PC already has this message.";
    for (answer, told) in [
        (never_comes(), None),
        (json!({ "waiting": false, "sent": true }), Some(too_late)),
    ] {
        let mut phone = Phone::keeping();
        phone.away_for_long();
        phone.send("hello", "id-1");
        phone.refused(Hold, "noHoldComputer");
        phone.press("removeQueue", "hello");
        phone.takes_back("hello");
        let mut again = phone.reopened(true);
        assert!(again.boxed.is_empty() && again.rows().is_empty());
        again.offline(false);
        assert_eq!(asked_last(&again)["sendRequestId"], "id-1");
        assert_eq!(asked_last(&again)["takeBack"], true);
        again.says_of_it(answer);
        assert_eq!(again.toasts, Vec::from_iter(told));
        assert!(again.record.is_none(), "{:?}", again.record);
        assert_eq!(again.called(Send), 0);
    }
}

/// Cancelled, and the same words are sent again with an Unsend: the copy the computer makes for that
/// time has the id the message goes under later. With two ids it came twice.
#[test]
fn the_same_words_sent_again_have_one_id_with_their_copy() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.press("removeQueue", "hello");
    phone.takes_back("hello");
    phone.send_with_unsend("hello", "id-2");
    let copies = |phone: &Phone| -> Vec<Value> {
        let asked = phone.calls.iter();
        asked
            .filter(|(method, params)| *method == Ask && params["op"] == "hold")
            .map(|(_, params)| params["body"]["sendRequestId"].clone())
            .collect()
    };
    assert_eq!(copies(&phone), ["id-1"]);
    for _ in 0..8 {
        phone.lose_all();
        phone.wait(1_000.0);
    }
    assert_eq!(phone.kept(), ["hello"]);
    phone.offline(false);
    assert_eq!(phone.ids(Send), ["id-1"]);

    // Also when a message that was typed before the Cancel leaves in between.
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.send_with_unsend("message 1", "id-2");
    phone.press("removeQueue", "hello");
    phone.takes_back("hello");
    phone.lose_all();
    phone.wait(5_000.0);
    assert_eq!(phone.kept(), ["message 1"]);
    phone.send_with_unsend("hello", "id-3");
    assert_eq!(copies(&phone), ["id-2", "id-1"]);

    // The same words twice are two messages.
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.refused(Hold, "noHoldComputer");
    phone.press("removeQueue", "hello");
    phone.takes_back("hello");
    phone.send_with_unsend("hello", "id-2");
    phone.send_with_unsend("hello", "id-3");
    assert_eq!(copies(&phone), ["id-1", "id-3"]);
}

/// "Too late" says that the first one arrived. The same words sent after that are a new message.
#[test]
fn the_same_words_sent_after_too_late_are_a_new_message() {
    let mut phone = Phone::cancelled();
    phone.offline(false);
    phone.says_of_it(json!({ "waiting": false, "sent": true }));
    assert_eq!(
        phone.toasts,
        ["Too late: Windows PC already has this message."]
    );
    phone.takes_back("hello");
    phone.send("hello", "id-2");
    for _ in 0..3 {
        phone.all_ok();
    }
    assert_eq!(phone.ids(Send), ["id-2"]);
}

/// Cancelled and sent again with an Unsend, and the computer is back before that is over: nobody
/// takes back what goes again in a moment, only an Undo does.
#[test]
fn a_message_that_is_about_to_go_again_is_not_taken_back() {
    let sent_again = || {
        let mut phone = Phone::cancelled();
        phone.takes_back("hello");
        phone.lose_all();
        phone.send_with_unsend("hello", "id-2");
        phone.offline(false);
        phone
    };
    let taken_back = |phone: &Phone| {
        let asked = phone.calls.iter();
        asked
            .filter(|(method, params)| *method == Ask && params["takeBack"] == true)
            .count()
    };
    let mut phone = sent_again();
    assert_eq!(taken_back(&phone), 0);
    phone.act(json!({ "type": "unsend" }));
    phone.wait(100.0);
    assert_eq!(taken_back(&phone), 1);

    // A computer that took the first one back says yes to the copy and keeps none. Put away now, the
    // phone sends the message itself.
    let mut phone = sent_again();
    phone.all_ok();
    assert_eq!(phone.called(Send), 0);
    phone.act(json!({ "type": "sendWaitingNow", "appLeft": true }));
    phone.all_ok();
    assert_eq!(phone.ids(Send), ["id-1"]);
    assert_eq!(taken_back(&phone), 0);
}

/// Cancelled and sent again, the message waits at another computer. Nothing is left on this device's
/// record that would take it back once more when the chat is opened again.
#[test]
fn a_message_sent_again_after_a_cancel_is_not_taken_back_later() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    let held =
        |id: &str| json!({ "id": id, "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let takes = |phone: &mut Phone, id: &str| {
        phone.held = vec![held(id)];
        let result = json!({ "held": held(id) });
        phone.answer(Hold, RpcOutcome::Ok { result });
    };
    phone.send("hello", "id-1");
    takes(&mut phone, "held-7");
    phone.press("removeQueue", "hello");
    phone.held.clear();
    let result = json!({ "cancelled": true, "text": "hello" });
    phone.answer(Unhold, RpcOutcome::Ok { result });
    phone.takes_back("hello");
    assert!(phone.record.is_some(), "its computer is still to refuse it");
    phone.send("hello", "id-2");
    assert_eq!(phone.ids(Hold), ["id-1", "id-1"]);
    takes(&mut phone, "held-8");
    assert!(phone.record.is_none(), "{:?}", phone.record);
    phone.offline(false);
    assert_eq!((phone.called(Ask), phone.called(Unhold)), (0, 1));
}

/// Its call was still out when another computer took it on hold, and answers after the Cancel.
#[test]
fn a_late_answer_after_a_cancel_says_that_it_was_too_late() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.offline(true);
    phone.wait(ALONE_MS);
    let (call, method, _) = phone.out.remove(0);
    assert_eq!(method, Send);
    let held = json!({ "id": "held-7", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.held = vec![held.clone()];
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.offline(false);
    phone.press("removeQueue", "hello");
    assert_eq!(phone.boxed, ["hello"]);
    assert!(phone.toasts.is_empty(), "{:?}", phone.toasts);
    phone.drive(Event::RpcSettled {
        request_id: call,
        outcome: Box::new(RpcOutcome::Ok { result: json!({}) }),
    });
    assert_eq!(
        phone.toasts,
        ["Too late: Windows PC already has this message."]
    );
}

impl Phone {
    /// This computer's entry is paired anew: from now on it may lead to another computer.
    fn paired_anew(&mut self) {
        self.computer.pairing = Some("pairing-2".into());
        self.tell();
    }

    /// The app is closed and opened again under another pairing. The chat hears of its computer
    /// before its record is read, or after it.
    fn reopened_under(&self, pairing: &str, told_first: bool) -> Self {
        let (key, record) = self.record.clone().expect("the device keeps it");
        let record = Event::StorageLoaded {
            key,
            value: Some(record),
        };
        let mut again = Phone::untold(Some(ALONE_MS));
        again.now_ms = self.now_ms + 5_000.0;
        again.computer.keeps_sends = true;
        again.computer.pairing = Some(pairing.into());
        if told_first {
            again.tell();
            again.drive(record);
        } else {
            again.drive(record);
            again.tell();
        }
        again
    }

    /// Every question about a message is answered: the computer doesn't know it.
    fn knows_nothing(&mut self) {
        while (self.out.first()).is_some_and(|(_, method, _)| *method == Ask) {
            self.says_of_it(json!({ "waiting": false, "sent": false }));
        }
    }
}

/// The message waits on the phone, or the app was closed right after Enter.
fn on_the_record() -> [Phone; 2] {
    let mut waits = Phone::keeping();
    waits.away_for_long();
    waits.send("hello", "id-1");
    waits.refused(Hold, "noHoldComputer");
    assert_eq!(waits.kept(), ["hello"]);
    let mut goes = Phone::keeping();
    goes.send("hello", "id-1");
    [waits, goes]
}

/// A kept message remembers its pairing. When its chat opens under another one, it stays there for
/// the person, whatever the app did or did not do before it was closed.
#[test]
fn a_kept_message_goes_only_under_its_own_pairing() {
    for phone in on_the_record() {
        for told_first in [true, false] {
            let mut again = phone.reopened_under("pairing-2", told_first);
            again.wait(60_000.0);
            again.knows_nothing();
            again.wait(60_000.0);
            again.knows_nothing();
            assert_eq!((again.called(Send), again.called(Hold)), (0, 0));
            assert_eq!(again.not_sent(), ["hello"]);
            let says = again.rows()[0].1["errorMessage"].to_string();
            assert!(says.contains("Windows PC was set up again"), "{says}");
            // Closed once more, it still doesn't go.
            let mut later = again.reopened_under("pairing-2", told_first);
            later.wait(60_000.0);
            assert_eq!(later.called(Send), 0);
            // The person decides that it is for this computer too.
            again.press("retryQueue", "hello");
            assert_eq!(again.ids(Send), ["id-1"]);

            let mut same = phone.reopened_under("pairing-1", told_first);
            same.wait(60_000.0);
            if same.called(Send) == 0 {
                same.knows_nothing();
            }
            assert_eq!(same.ids(Send), ["id-1"]);
        }
    }
}

#[test]
fn a_kept_message_without_a_pairing_does_not_go_by_itself() {
    for mut phone in on_the_record() {
        let (_, record) = phone.record.as_mut().expect("the device keeps it");
        let without = record.replace(",\"pairing\":\"pairing-1\"", "");
        assert_ne!(*record, without);
        *record = without;
        let mut again = phone.reopened_under("pairing-1", true);
        again.wait(60_000.0);
        again.knows_nothing();
        assert_eq!(again.called(Send), 0);
        assert_eq!(again.not_sent(), ["hello"]);
    }
}

/// The same in a chat that is open while its computer is paired anew.
#[test]
fn nothing_that_waits_in_an_open_chat_goes_under_another_pairing() {
    // Kept on the phone.
    let [mut phone, _] = on_the_record();
    phone.paired_anew();
    phone.offline(false);
    phone.wait(60_000.0);
    assert_eq!(phone.called(Send), 0);
    assert_eq!(phone.not_sent(), ["hello"]);
    // What is written from now on goes, and takes nothing along.
    phone.send("second", "id-2");
    phone.ok(Save);
    assert_eq!(phone.ids(Send), ["id-2"]);

    // On its way, and about to go again.
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.lost(Send);
    phone.paired_anew();
    phone.wait(20_000.0);
    assert_eq!(phone.called(Send), 1);
    assert_eq!(phone.not_sent(), ["hello"]);

    // In the time of its Unsend.
    let mut phone = Phone::keeping();
    phone.send_with_unsend("hello", "id-1");
    phone.all_ok();
    phone.paired_anew();
    let pushed = phone.called(Save);
    phone.wait(6_000.0);
    assert_eq!((phone.called(Send), phone.called(Save)), (0, pushed));
    assert_eq!(phone.not_sent(), ["hello"]);

    // Another computer is asked to hold the first of two.
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    phone.send("second", "id-2");
    phone.paired_anew();
    phone.refused(Hold, "noHoldComputer");
    assert_eq!(phone.ids(Hold), ["id-1"]);
    phone.offline(false);
    assert_eq!(phone.called(Send), 0);
    assert_eq!(phone.not_sent(), ["hello", "second"]);
}

/// Retry takes the earlier ones along that missed the connection too, but none that was written for
/// the computer before.
#[test]
fn a_retry_takes_nothing_along_that_was_written_under_another_pairing() {
    let mut phone = Phone::new(Some(ALONE_MS));
    phone.give_up("hello", "id-1");
    phone.paired_anew();
    phone.send("second", "id-2");
    phone.lose_all();
    assert_eq!(phone.not_sent(), ["hello", "second"]);
    phone.offline(false);
    phone.lose_all();
    let before = phone.called(Send);
    phone.press("retryQueue", "second");
    assert_eq!(phone.ids(Send)[before..], ["id-2"]);
    assert_eq!(phone.not_sent(), ["hello"]);
}

/// The phone tries another address for the same computer, finds nothing there and goes back to the
/// one before, with its pairing: what waits goes on waiting, and goes.
#[test]
fn what_waits_survives_a_try_at_another_address() {
    let [mut phone, _] = on_the_record();
    phone.paired_anew();
    phone.wait(20_000.0);
    assert_eq!(phone.kept(), ["hello"]);
    // Written during the try: for that pairing, behind the first one.
    phone.send("second", "id-2");
    phone.wait(20_000.0);
    assert_eq!(phone.kept(), ["hello", "second"]);
    phone.computer.pairing = Some("pairing-1".into());
    phone.tell();
    phone.wait(20_000.0);
    assert_eq!(phone.called(Send), 0);
    phone.offline(false);
    phone.wait(60_000.0);
    assert_eq!(phone.ids(Send), ["id-1"]);
    assert_eq!(phone.not_sent(), ["second"]);
}

/// What nothing can hold goes no further either: its words are the chat box's again, and pictures
/// alone stay as "Not sent".
#[test]
fn a_compact_a_side_question_or_pictures_do_not_go_on_under_another_pairing() {
    for (kind, text, pictures) in [
        ("compact", "hello", json!([])),
        ("send", "/btw hello", json!([])),
        ("send", "", json!(["/tmp/picture.png"])),
    ] {
        // Paired anew before its words are saved, or after that.
        for saved in [false, true] {
            let what = format!("{kind} {text:?}, saved: {saved}");
            let mut phone = Phone::keeping();
            *phone.core.state_mut().session.queue_prompts = Some(Vec::new());
            phone.act(json!({ "type": kind, "text": text, "imagePaths": pictures,
                "sendRequestId": "id-1", "draftVersion": { "draftId": "draft-1", "revision": 1 } }));
            if saved {
                phone.ok(Save);
            }
            assert_eq!(phone.out.len(), 1, "{what}: {:?}", phone.calls);
            let (_, method, _) = phone.out[0].clone();
            assert_eq!(method == Save, !saved, "{what}");
            phone.lost(method);
            let before = phone.calls.len();
            phone.paired_anew();
            for _ in 0..20 {
                phone.wait(5_000.0);
            }
            // A picture that left before the connection broke can still be asked
            // about by id. No draft, words or paths may leave with the question.
            let after = &phone.calls[before..];
            if saved && text.is_empty() {
                assert_eq!(
                    after,
                    &[(
                        Ask,
                        json!({
                            "op": "check", "handlesUnknown": true, "holdId": "unsend-id-1", "sendRequestId": "id-1"
                        })
                    )],
                    "{what}"
                );
            } else {
                assert!(after.is_empty(), "{what}: {after:?}");
            }
            let unsent = &phone.core.state().composer.unsent;
            if text.is_empty() {
                assert!(phone.boxed.is_empty(), "{what}: {:?}", phone.boxed);
                assert_eq!(unsent.len(), 1, "{what}");
                assert!(!unsent[0].waits, "{what}");
            } else {
                assert!(unsent.is_empty(), "{what}");
                assert_eq!(phone.boxed.len(), 1, "{what}: {:?}", phone.boxed);
                assert!(
                    phone.boxed[0].contains("hello"),
                    "{what}: {:?}",
                    phone.boxed
                );
            }
        }
    }
}

/// The first list is still out when a hold is answered and its message is taken back at once. What
/// else is held for the chat shows all the same.
#[test]
fn a_dropped_first_list_is_asked_for_again() {
    let mut phone = Phone::untold(Some(WITH_HOLDER_MS));
    phone.list_hangs = true;
    phone.tell();
    phone.offline(true);
    phone.wait(WITH_HOLDER_MS);
    phone.send("hello", "id-1");
    let held = json!({ "id": "held-1", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    let result = json!({ "held": held });
    phone.answer(Hold, RpcOutcome::Ok { result });
    phone.press("removeQueue", "hello");
    while !phone.out.is_empty() {
        let (_, method, _) = phone.out[0].clone();
        let result = json!({ "cancelled": true, "waiting": false, "sent": false });
        phone.answer(method, RpcOutcome::Ok { result });
    }
    let earlier = json!({ "id": "held-0", "text": "second", "heldAtMs": 0 });
    phone.late_lists(&[earlier.clone()]);
    phone.list_hangs = false;
    phone.held = vec![earlier];
    phone.wait(6_000.0);
    assert_eq!(phone.kept(), ["second"]);
}

/// The first message lost its answer, and while another computer was asked to hold it the second one
/// stepped forward. The first one goes again before the second leaves.
#[test]
fn a_message_that_goes_again_gets_back_in_front_of_a_later_one() {
    let mut phone = Phone::keeping();
    phone.send("hello", "id-1");
    phone.ok(Save);
    phone.wait(10.0);
    phone.send("second", "id-2");
    // The first call breaks off just as its retry window ends, before the next tick.
    phone.now_ms += ALONE_MS;
    phone.slow_disk = true;
    phone.lost(Send);
    phone.refused(Hold, "noHoldComputer");
    // Its connection is there, so what is kept goes at once.
    phone.answers();
    phone.has_written();
    for _ in 0..8 {
        let Some((_, method, _)) = phone.out.first().cloned() else {
            break;
        };
        phone.ok(method);
    }
    assert_eq!(phone.ids(Send), ["id-1", "id-1", "id-2"]);
}

/// Another computer gives a message back after a day, and its own computer had it all the time.
#[test]
fn a_message_another_computer_gives_back_is_asked_about() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.send("hello", "id-1");
    let held = json!({ "id": "held-1", "text": "hello", "heldAtMs": 1, "sendRequestId": "id-1" });
    phone.answer(
        Hold,
        RpcOutcome::Ok {
            result: json!({ "held": held }),
        },
    );
    phone.held = vec![json!({ "id": "held-1", "text": "hello", "heldAtMs": 1,
        "sendRequestId": "id-1", "returned": "Not sent: Windows PC was offline for a day." })];
    phone.offline(false);
    phone.wait(6_000.0);
    phone.answer(
        Unhold,
        RpcOutcome::Ok {
            result: json!({ "cancelled": true, "text": "hello" }),
        },
    );
    assert_eq!(phone.boxed, ["hello"]);
    phone.held.clear();
    phone.wait(6_000.0);
    let (_, method, params) = phone.out[0].clone();
    assert_eq!((method, &params["takeBack"]), (Ask, &json!(true)));
    phone.says_of_it(json!({ "waiting": false, "sent": true }));
    assert_eq!(
        phone.toasts,
        ["Too late: Windows PC already has this message."]
    );
}

/// After more than a day its computer has forgotten a message, so nobody can say any more whether it
/// got there.
#[test]
fn a_message_from_before_a_day_says_that_it_may_have_arrived() {
    for offline in [true, false] {
        let [mut phone, _] = on_the_record();
        phone.now_ms += 30.0 * 60.0 * 60.0 * 1_000.0;
        phone.offline(offline);
        phone.wait(1_000.0);
        assert_eq!(phone.boxed, ["hello"]);
        assert_eq!(phone.toasts.len(), 1, "{:?}", phone.toasts);
        assert!(phone.toasts[0].contains("may already have this message"));
        assert_eq!(phone.called(Send), 0);
    }
}

const PICKED: &str = "[Image #1](ghostex-upload:7)";
const LANDED: &str = "[Image #1](/tmp/first.png)";

impl Phone {
    fn keep_pictures(&mut self, id: &str, text: &str, delay: i64) {
        self.act(json!({
            "type": "keepPictures", "sendRequestId": id, "pairing": "pairing-1",
            "text": text, "sentAtMs": self.now_ms as i64, "unsendMs": delay,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 2 }
        }));
    }

    fn uploaded(&mut self, id: &str, pairing: &str, text: &str) {
        self.act(json!({
            "type": "picturesUploaded", "sendRequestId": id, "pairing": pairing, "text": text
        }));
    }

    fn uploads(&self) -> Vec<&Value> {
        self.asked
            .iter()
            .filter(|(name, _)| name == "uploadKeptPictures")
            .map(|(_, params)| params)
            .collect()
    }
}

#[test]
fn picture_only_survives_restart_and_a_lost_upload_answer() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    phone.keep_pictures("id-1", PICKED, 0);
    phone.keep_pictures("id-1", PICKED, 0);
    assert!(phone.calls.is_empty() && phone.uploads().is_empty());
    let record: Value = serde_json::from_str(&phone.record.as_ref().unwrap().1).unwrap();
    assert_eq!(record.as_array().unwrap().len(), 1);
    assert!(record[0]["unsent"]["picturesAtMs"].is_number());
    assert_eq!(record[0]["text"], PICKED);
    assert_eq!(
        record[0]["unsent"]["text"], "",
        "nothing an old Retry can send"
    );
    assert_ne!(record[0]["unsent"]["waits"], true);

    for told_first in [true, false] {
        let mut again = phone.reopened_under("pairing-1", told_first);
        assert!(again.asked.iter().any(|(name, params)| {
            name == "pictureQueueReady" && params["ids"] == json!(["id-1"])
        }));
        assert_eq!(again.uploads()[0]["text"], PICKED);
        again.wait(31_000.0);
        assert_eq!(again.uploads().len(), 2);
        assert!(again.calls.is_empty());
        again.uploaded("id-1", "pairing-1", LANDED);
        again.uploaded("id-1", "pairing-1", LANDED);
        assert_eq!(again.ids(Send), ["id-1"]);
        assert_eq!(again.out[0].2["text"], LANDED);
        again.lost(Send);
        again.wait(2_000.0);
        assert_eq!(again.ids(Send), ["id-1", "id-1"]);
        assert_eq!(again.out[0].2["text"], LANDED);
        again.ok(Send);
        again.wait(60_000.0);
        assert!(again.record.is_none());
        assert_eq!(again.uploads().len(), 2);
    }
}

#[test]
fn mixed_pictures_keep_their_place_and_later_messages_wait() {
    let mut phone = Phone::keeping();
    phone.away_for_long();
    let typed = "hello [Image #1](ghostex-upload:7) [Image #2](/tmp/on-pc.png) [Image #3](ghostex-upload:5)";
    let complete = "hello [Image #1](/tmp/a.png) [Image #2](/tmp/on-pc.png) [Image #3](/tmp/b.png)";
    // Same millisecond. Both the pictures and the messages have an order.
    phone.keep_pictures("id-1", typed, 0);
    phone.keep_pictures("id-2", "second [Image #1](/tmp/another.png)", 0);
    phone.send("third", "id-3");
    assert_eq!(phone.kept(), ["hello", "second", "third"]);
    phone.offline(false);
    phone.uploaded("id-1", "pairing-2", complete);
    phone.uploaded("id-1", "pairing-1", "hello");
    phone.uploaded("id-1", "pairing-1", "hello [Image #1](/tmp/a.png)");
    assert!(phone.calls.is_empty());
    phone.uploaded("id-1", "pairing-1", complete);
    assert_eq!(phone.out[0].2["text"], complete);
    for _ in 0..3 {
        phone.ok(Send);
    }
    assert_eq!(phone.ids(Send), ["id-1", "id-2", "id-3"]);
    assert!(phone.record.is_none());
}

#[test]
fn cancelling_an_upload_or_expiring_it_ignores_a_late_answer() {
    for expire in [false, true] {
        let mut phone = Phone::keeping();
        let text = format!("hello {PICKED}");
        phone.keep_pictures("id-1", &text, 0);
        assert_eq!(phone.uploads().len(), 1);
        if expire {
            phone.wait(25.0 * 3_600_000.0);
        } else {
            phone.press("removeQueue", "hello");
        }
        assert_eq!(phone.boxed, [text]);
        phone.uploaded("id-1", "pairing-1", &format!("hello {LANDED}"));
        phone.wait(60_000.0);
        assert_eq!(phone.uploads().len(), 1);
        assert_eq!(
            phone.called(Send) + phone.called(Queue) + phone.called(Hold),
            0
        );
    }
}

#[test]
fn an_uploaded_picture_keeps_its_undo_time_and_computer() {
    let mut phone = Phone::keeping();
    phone.offline(true);
    phone.keep_pictures("id-1", LANDED, 5_000);
    let mut other = phone.reopened_under("pairing-2", true);
    other.wait(30_000.0);
    assert!(other.calls.is_empty() && other.uploads().is_empty());
    phone.offline(false);
    phone.wait(4_999.0);
    assert!(phone.calls.is_empty());
    phone.wait(1.0);
    assert_eq!(phone.ids(Send), ["id-1"]);
    assert_eq!(phone.out[0].2["text"], LANDED);
}

#[test]
fn pictures_wait_for_the_record_to_be_written_even_when_the_first_write_failed() {
    let mut phone = Phone::keeping();
    phone.slow_disk = true;
    phone.keep_pictures("id-1", PICKED, 0);
    assert!(phone.uploads().is_empty() && phone.calls.is_empty());
    let (key, _) = phone.record.clone().expect("a durable record");
    let failed = phone
        .writes
        .iter()
        .position(
            |event| matches!(event, Event::StorageWritten {key: written, ..} if *written == key),
        )
        .expect("waiting for its write");
    phone.writes.remove(failed);
    phone.drive(Event::StorageWritten {
        key,
        error: Some("no room".to_string()),
    });
    phone.has_written();
    assert!(phone.uploads().is_empty() && phone.calls.is_empty());
    phone.wait(5_000.0);
    assert_eq!(phone.uploads().len(), 1);
    phone.slow_disk = true;
    phone.uploaded("id-1", "pairing-1", LANDED);
    assert!(phone.calls.is_empty());
    phone.has_written();
    assert_eq!(phone.ids(Send), ["id-1"]);
}
