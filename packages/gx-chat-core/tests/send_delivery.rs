//! A message from the chat box goes to the agent exactly once, is never handed back for a failure
//! time can fix, and stays in the chat saying why for one time cannot (CDXC:SessionChat 2026-11-11
//! in `composer/delivery.rs`). The core is driven as its host drives it: actions in, every effect
//! performed, gxserver's answers chosen by the test.

use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome, StorageKey, TranscriptItem,
    UserAction,
};
use serde_json::{json, Value};

/// What a dropped connection reads as on the desktop: words and no code.
const RESET: &str = "Could not read gxserver response: the connection to 127.0.0.1:58744 was \
closed before an answer arrived (Connection reset by peer (os error 54)).";

/// The host of one chat: it performs what the core asks and keeps what a test reads.
struct Host {
    core: ChatCore,
    now_ms: f64,
    turn: u128,
    /// The delivery calls still waiting for gxserver's answer: (request id, method, params).
    out: Vec<(u64, ChatRpcMethod, Value)>,
    /// The calls gxserver keeps a copy of while a message waits out its Unsend.
    held: Vec<Value>,
    /// Those copies by the name gxserver has for each: when it goes out by itself, `None` once dropped.
    copies: Vec<(String, Option<f64>)>,
    /// Every delivery call ever made, in order.
    delivered: Vec<(ChatRpcMethod, Value)>,
    /// The host actions the core raised, by name, with their params.
    host_actions: Vec<(String, Value)>,
    /// Client storage refuses every write.
    storage_fails: bool,
    unreachable: bool,
    interrupted: bool,
    delay_ms: f64,
    delayed: Vec<(f64, u64, RpcOutcome)>,
    record: Option<String>,
    checks: Vec<Value>,
    notices: Vec<String>,
    returned_drafts: usize,
}

fn delivers(method: &ChatRpcMethod) -> bool {
    matches!(
        method,
        ChatRpcMethod::SendSessionChatMessage | ChatRpcMethod::QueueSessionChatPrompt
    )
}

impl Host {
    fn new() -> Self {
        let mut core = ChatCore::new();
        core.state_mut().session.agent = Some("claude".into());
        core.state_mut().core.controller_started = true;
        Self {
            core,
            now_ms: 1_794_358_800_000.0,
            turn: 0,
            out: Vec::new(),
            held: Vec::new(),
            copies: Vec::new(),
            delivered: Vec::new(),
            host_actions: Vec::new(),
            storage_fails: false,
            unreachable: false,
            interrupted: false,
            delay_ms: 0.0,
            delayed: Vec::new(),
            record: None,
            checks: Vec::new(),
            notices: Vec::new(),
            returned_drafts: 0,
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

    /// One event, then everything it asks for until only gxserver's answers are owed.
    fn drive(&mut self, event: Event) {
        let context = self.context();
        let mut effects = self.core.handle(event, context);
        for _ in 0..40 {
            if effects.is_empty() {
                return;
            }
            let mut next = Vec::new();
            for effect in std::mem::take(&mut effects) {
                let mut response = RpcOutcome::Ok { result: json!({}) };
                if let Effect::WriteStorage { key, value, .. } = &effect {
                    if key.store == "unsend" && !self.storage_fails {
                        self.record.clone_from(value);
                    }
                }
                if let Effect::Toast { message, .. } = &effect {
                    self.notices.push(message.clone());
                }
                if let Effect::SendRpc {
                    method: ChatRpcMethod::ReadNativeComposer,
                    ..
                } = &effect
                {
                    self.returned_drafts += 1;
                }
                if let Effect::SendRpc {
                    method: ChatRpcMethod::HoldSessionChatAnswer,
                    params,
                    request_id,
                } = &effect
                {
                    if params["op"] == "hold" {
                        self.held.push(params["body"].clone());
                    }
                    let name = params["holdId"].as_str().unwrap().to_string();
                    let known = self.copies.iter().position(|(held, _)| *held == name);
                    let sent = known
                        .is_some_and(|at| self.copies[at].1.is_some_and(|due| due <= self.now_ms));
                    if self.unreachable {
                        response = RpcOutcome::Err {
                            code: Some("unreachable".into()),
                            message: RESET.into(),
                            endpoint: None,
                        };
                    } else {
                        match (params["op"].as_str(), known) {
                            // As gxserver does it: a name it has, dropped or not, stays as it is.
                            (Some("hold"), None) => {
                                let goes = self.now_ms + params["forMs"].as_f64().unwrap();
                                self.copies.push((name, Some(goes)));
                            }
                            (Some("cancel"), at) => {
                                if !sent {
                                    match at {
                                        Some(at) => self.copies[at].1 = None,
                                        None => self.copies.push((name, None)),
                                    }
                                }
                                response = RpcOutcome::Ok {
                                    result: json!({"cancelled":!sent,"sent":sent}),
                                };
                            }
                            (Some("check"), at) => {
                                self.checks.push((**params).clone());
                                let waiting =
                                    !sent && at.is_some_and(|at| self.copies[at].1.is_some());
                                response = RpcOutcome::Ok {
                                    result: if self.interrupted {
                                        json!({"waiting":params["handlesUnknown"] != true,"sent":false,"unknown":true})
                                    } else {
                                        json!({"waiting":waiting,"sent":sent})
                                    },
                                };
                            }
                            _ => {}
                        }
                    }
                    if self.delay_ms > 0.0 && params["op"] != "hold" {
                        self.delayed
                            .push((self.now_ms + self.delay_ms, *request_id, response));
                        continue;
                    }
                }
                let answer = match effect {
                    Effect::WriteStorage { key, .. } => Event::StorageWritten {
                        key,
                        error: self.storage_fails.then(|| "The disk is full.".to_string()),
                    },
                    Effect::FlushStorage { store } => Event::StorageWritten {
                        key: StorageKey {
                            store,
                            suffix: String::new(),
                        },
                        error: self.storage_fails.then(|| "The disk is full.".to_string()),
                    },
                    Effect::SendRpc {
                        request_id,
                        method,
                        params,
                    } if delivers(&method) => {
                        // It takes its copy's place.
                        for copy in &mut self.copies {
                            if params["heldAs"] == copy.0.as_str() {
                                copy.1 = None;
                            }
                        }
                        self.delivered.push((method.clone(), (*params).clone()));
                        self.out.push((request_id, method, *params));
                        continue;
                    }
                    // The draft push and the reads answer at once.
                    Effect::SendRpc { request_id, .. } => Event::RpcSettled {
                        request_id,
                        outcome: Box::new(response),
                    },
                    Effect::HostAction { action, params } => {
                        self.host_actions.push((action, *params));
                        continue;
                    }
                    _ => continue,
                };
                let context = self.context();
                next.extend(self.core.handle(answer, context));
            }
            effects = next;
        }
        panic!("the core never settled");
    }

    fn act(&mut self, action: Value) {
        let action: UserAction = serde_json::from_value(action).expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    fn send(&mut self, text: &str, id: &str) {
        self.act(json!({ "type": "send", "text": text, "sendRequestId": id,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } }));
    }

    /// gxserver answers the oldest delivery call still out.
    fn answer(&mut self, outcome: RpcOutcome) {
        let (request_id, ..) = self.out.remove(0);
        self.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        });
    }

    fn ok(&mut self) {
        self.answer(RpcOutcome::Ok { result: json!({}) });
    }

    fn refuse(&mut self, code: Option<&str>, message: &str) {
        self.answer(RpcOutcome::Err {
            code: code.map(str::to_string),
            message: message.to_string(),
            endpoint: Some("/api/sendSessionChatMessage".into()),
        });
    }

    /// The clock moves on and the host's timer fires.
    fn wait(&mut self, ms: f64) {
        self.now_ms += ms;
        self.drive(Event::Tick);
        while let Some(at) = self
            .delayed
            .iter()
            .position(|(due, _, _)| *due <= self.now_ms)
        {
            let (_, request_id, outcome) = self.delayed.remove(at);
            self.drive(Event::RpcSettled {
                request_id,
                outcome: Box::new(outcome),
            });
        }
    }

    /// The user's rows the chat draws: (text, its `startupDelivery`).
    fn rows(&mut self) -> Vec<(String, Value)> {
        let context = self.context();
        ghostex_gx_chat_core::transcript::rows::rows(self.core.state(), &context)
            .into_iter()
            .filter_map(|item| match item {
                TranscriptItem::Message { message } => Some(message),
                _ => None,
            })
            .filter(|message| message.get("role").and_then(Value::as_str) == Some("user"))
            .map(|message| {
                let row = serde_json::to_value(&message).unwrap();
                (
                    row["text"]
                        .as_str()
                        .or(row["markdown"].as_str())
                        .unwrap_or_default()
                        .to_string(),
                    row["startupDelivery"].clone(),
                )
            })
            .collect()
    }

    /// The ids every delivery call so far went under.
    fn ids(&self) -> Vec<String> {
        self.delivered
            .iter()
            .map(|(_, params)| params["sendRequestId"].as_str().unwrap_or("").to_string())
            .collect()
    }

    /// The texts handed back to the chat box.
    fn handed_back(&self) -> Vec<String> {
        self.host_actions
            .iter()
            .filter(|(action, _)| action == "submissionFailed")
            .map(|(_, params)| params["text"].as_str().unwrap_or("").to_string())
            .collect()
    }

    fn error_line(&self) -> Option<String> {
        self.core.state().core.operation_error.clone()
    }
}

#[test]
fn a_rejected_remote_folder_returns_the_message_without_sending_the_words_alone() {
    let mut host = Host::new();
    host.act(json!({ "type": "attachmentsStarted", "id": "folder" }));
    host.send("Keep this draft", "id-1");
    let reason = "The folder contains more than 200 files and subfolders.";
    host.act(json!({
        "type": "attachmentsFinished", "id": "folder", "paths": [], "error": reason
    }));
    assert_eq!(host.error_line().as_deref(), Some(reason));
    host.wait(60_000.0);
    assert!(host.delivered.is_empty());
    assert!(host.held.is_empty());
    assert_eq!(host.handed_back(), ["Keep this draft"]);
}

#[test]
fn a_message_that_arrives_twice_under_one_id_goes_once() {
    let mut host = Host::new();
    host.send("hello", "id-1");
    // The chat box could not see it taken and sent the same action again, twice.
    host.send("hello", "id-1");
    host.send("hello", "id-1");
    assert_eq!(host.delivered.len(), 1, "one call to gxserver");
    assert_eq!(host.ids(), ["id-1"]);
    assert_eq!(host.rows().len(), 1, "one row for it");
    let document = serde_json::to_value(host.core.document()).unwrap();
    assert_eq!(document["submissionsReceived"], 1);
    assert_eq!(document["sendsTaken"], json!(["id-1"]));
    host.ok();
    // And again after it was delivered: still the same message.
    host.send("hello", "id-1");
    assert_eq!(host.delivered.len(), 1);
    assert!(host.handed_back().is_empty());

    // Another Enter on the same words is another message.
    host.send("hello", "id-2");
    assert_eq!(host.ids(), ["id-1", "id-2"]);
}

#[test]
fn a_send_ghostex_did_not_answer_goes_again_by_itself_under_the_same_id() {
    let mut host = Host::new();
    host.send("hello", "id-1");
    assert!(host.rows()[0].1.is_null(), "a send on its ordinary way");
    // gxserver restarts under it, and stays away for a long while.
    for attempt in 1..=12 {
        host.refuse(None, RESET);
        assert!(
            host.handed_back().is_empty(),
            "attempt {attempt}: never handed back to the chat box"
        );
        assert_eq!(host.error_line(), None, "attempt {attempt}: no error line");
        let rows = host.rows();
        assert_eq!(rows.len(), 1, "attempt {attempt}: one row, the same one");
        assert_eq!(rows[0].1["state"], "waiting");
        let why = rows[0].1["waitReason"].as_str().unwrap();
        assert!(why.starts_with("Ghostex may be restarting."), "{why}");
        assert!(!why.contains("os error"), "no socket words on screen");
        let document = serde_json::to_value(host.core.document()).unwrap();
        assert_eq!(document["sendHeld"], why, "the host's log has the reason");
        assert!(host.out.is_empty(), "nothing out while it waits");
        // The reads' ladder: 2 s at first, 15 s at most.
        host.wait(15_000.0);
        assert_eq!(host.out.len(), 1, "attempt {attempt}: it went again");
    }
    host.ok();
    assert_eq!(host.delivered.len(), 13);
    assert!(
        host.ids().iter().all(|id| id == "id-1"),
        "every attempt is the same send to gxserver"
    );
    assert!(host.rows()[0].1.is_null(), "sent: the note is gone");
    assert!(host.handed_back().is_empty());
    assert_eq!(
        host.host_actions
            .iter()
            .filter(|(action, _)| action == "draftSubmitted")
            .count(),
        1
    );
}

#[test]
fn a_starting_or_busy_ghostex_is_waited_out_too() {
    for (code, says) in [
        ("serverStarting", "Ghostex is starting."),
        ("sendInProgress", "Ghostex is still sending this message."),
        ("unreachable", "Ghostex may be restarting."),
    ] {
        let mut host = Host::new();
        host.send("hello", "id-1");
        host.refuse(Some(code), "gxserver's own words");
        let rows = host.rows();
        assert_eq!(rows[0].1["state"], "waiting", "{code}");
        assert!(
            rows[0].1["waitReason"].as_str().unwrap().starts_with(says),
            "{code}"
        );
        // Two seconds on it goes again.
        host.wait(1_900.0);
        assert!(host.out.is_empty(), "{code}: not before its time");
        host.wait(200.0);
        assert_eq!(host.out.len(), 1, "{code}");
        host.ok();
        assert_eq!(host.ids(), ["id-1", "id-1"], "{code}");
        assert!(host.handed_back().is_empty(), "{code}");
    }
}

#[test]
fn a_send_ghostex_refused_stays_in_the_chat_and_says_why() {
    let mut host = Host::new();
    host.send("hello", "id-1");
    host.refuse(Some("notFound"), "The session no longer exists.");
    assert!(
        host.handed_back().is_empty(),
        "not moved back to the chat box"
    );
    assert_eq!(
        host.error_line(),
        None,
        "the row says it, not an error line"
    );
    let rows = host.rows();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].1["state"], "failed");
    assert_eq!(
        rows[0].1["errorMessage"],
        "Not sent. This chat was closed somewhere else. Pick another one in the sidebar."
    );
    let prompt_id = rows[0].1["promptId"].as_str().unwrap().to_string();
    assert!(prompt_id.starts_with("unsent:"));
    // Waiting does not send it.
    host.wait(60_000.0);
    assert!(host.out.is_empty());
    assert_eq!(host.rows()[0].1["state"], "failed", "it stays");

    // Retry: the same message, the same row, the same id.
    host.act(json!({ "type": "retryQueue", "promptId": prompt_id }));
    assert_eq!(host.out.len(), 1);
    assert_eq!(host.ids(), ["id-1", "id-1"]);
    assert_eq!(host.out[0].2["text"], "hello");
    let rows = host.rows();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.is_null(), "on its way again");
    host.ok();
    assert_eq!(host.rows().len(), 1);
    assert!(host.handed_back().is_empty());
}

#[test]
fn edit_gives_an_unsent_message_back_to_the_chat_box_and_remove_drops_it() {
    let mut host = Host::new();
    host.send("first", "id-1");
    host.refuse(Some("invalidParams"), "The message is too long.");
    host.send("second", "id-2");
    host.refuse(Some("invalidParams"), "The message is too long.");
    let rows = host.rows();
    assert_eq!(
        rows.iter()
            .map(|(_, note)| note["state"].as_str().unwrap_or(""))
            .collect::<Vec<_>>(),
        ["failed", "failed"]
    );
    let first = rows[0].1["promptId"].as_str().unwrap().to_string();
    let second = rows[1].1["promptId"].as_str().unwrap().to_string();

    host.act(json!({ "type": "editUnsent", "promptId": first }));
    assert_eq!(host.handed_back(), ["first"], "Edit asked for it");
    assert_eq!(host.error_line(), None);
    assert_eq!(host.rows().len(), 1);

    host.act(json!({ "type": "removeQueue", "promptId": second }));
    assert!(host.rows().is_empty());
    assert_eq!(host.handed_back(), ["first"]);
    assert_eq!(host.delivered.len(), 2, "neither went again");

    // The phone's Edit is the queue row's: Remove with `edit`.
    host.send("third", "id-3");
    host.refuse(Some("invalidParams"), "The message is too long.");
    let third = host.rows()[0].1["promptId"].as_str().unwrap().to_string();
    host.act(json!({ "type": "removeQueue", "promptId": third, "edit": true }));
    assert_eq!(host.handed_back(), ["first", "third"]);
    assert!(host.rows().is_empty());
}

#[test]
fn a_send_whose_outcome_ghostex_cannot_tell_is_retried_as_a_new_send() {
    let mut host = Host::new();
    host.send("hello", "id-1");
    host.refuse(
        Some("sendOutcomeUnknown"),
        "Ghostex could not tell whether this message reached the agent.",
    );
    let prompt_id = host.rows()[0].1["promptId"].as_str().unwrap().to_string();
    host.act(json!({ "type": "retryQueue", "promptId": prompt_id }));
    let ids = host.ids();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[1], "id-1", "that id can never be delivered again");
    assert!(!ids[1].is_empty());
}

#[test]
fn the_message_behind_one_that_was_refused_still_goes() {
    let mut host = Host::new();
    host.send("first", "id-1");
    host.send("second", "id-2");
    assert_eq!(host.out.len(), 1, "one at a time, in order");
    host.refuse(Some("notFound"), "The session no longer exists.");
    assert_eq!(host.out.len(), 1, "the second went");
    assert_eq!(host.out[0].2["text"], "second");
    host.ok();
    assert!(host.handed_back().is_empty());
    let rows = host.rows();
    assert_eq!(rows[0].1["state"], "failed");
    assert!(rows[1].1.is_null());
}

#[test]
fn a_queued_message_is_waited_out_and_kept_the_same_way() {
    let mut host = Host::new();
    // A gxserver that keeps a queue, empty so far.
    *host.core.state_mut().session.queue_prompts = Some(Vec::new());
    host.act(
        json!({ "type": "queue", "text": "later", "sendRequestId": "id-q",
        "draftVersion": { "draftId": "draft-q", "revision": 1 } }),
    );
    assert_eq!(host.out[0].1, ChatRpcMethod::QueueSessionChatPrompt);
    host.refuse(None, RESET);
    assert!(host.handed_back().is_empty());
    host.wait(2_000.0);
    assert_eq!(host.out.len(), 1, "it went again");
    assert_eq!(host.ids(), ["id-q", "id-q"]);
    host.refuse(Some("badRequest"), "Too many messages are already waiting.");
    assert!(host.handed_back().is_empty());
    let rows = host.rows();
    assert_eq!(rows.len(), 1, "it stays in the chat as a row");
    assert_eq!(rows[0].1["state"], "failed");
    let prompt_id = rows[0].1["promptId"].as_str().unwrap().to_string();
    host.act(json!({ "type": "retryQueue", "promptId": prompt_id }));
    assert_eq!(host.out[0].1, ChatRpcMethod::QueueSessionChatPrompt);
    assert_eq!(host.ids(), ["id-q", "id-q", "id-q"]);
}

#[test]
fn a_call_that_is_out_for_a_while_says_it_is_still_sending() {
    let mut host = Host::new();
    host.send("hello", "id-1");
    host.wait(1_000.0);
    assert!(host.rows()[0].1.is_null(), "an ordinary send says nothing");
    host.wait(2_000.0);
    let rows = host.rows();
    assert_eq!(rows[0].1["state"], "sending");
    assert!(rows[0].1["waitReason"].is_null());
    host.ok();
    assert!(host.rows()[0].1.is_null());
}

#[test]
fn escape_while_a_send_waits_to_go_again_is_the_users_own_cancel() {
    let mut host = Host::new();
    host.send("hello", "id-1");
    host.refuse(None, RESET);
    host.act(json!({ "type": "interrupt" }));
    assert_eq!(host.handed_back(), ["hello"]);
    host.wait(20_000.0);
    assert!(host.out.is_empty(), "it does not go after that");
}

#[test]
fn a_full_disk_neither_stops_a_send_nor_hands_a_sent_message_back() {
    let mut host = Host::new();
    host.storage_fails = true;
    host.send("hello", "id-1");
    assert_eq!(
        host.out.len(),
        1,
        "the message goes without its draft record"
    );
    host.ok();
    assert!(
        host.handed_back().is_empty(),
        "a delivered message is never handed back to be sent again"
    );
    assert_eq!(host.error_line(), None);
    assert_eq!(host.delivered.len(), 1);
}

/// The row a host draws on the Enter itself is the row the core then draws for the message: the
/// same projection, so nothing about it changes when the core's row takes its place.
#[test]
fn the_row_drawn_at_enter_is_the_row_the_core_draws() {
    use ghostex_gx_chat_core::composer::delivery::{sent_row, sent_row_state, SentRow};
    let text = "look at this\n[Image #1](/Users/me/Screenshots/shot@2x.png)\n> a quoted line\n\nand `code`";
    for working in [false, true] {
        let mut host = Host::new();
        if working {
            host.core.state_mut().session.server_working = true;
        }
        host.send(text, "id-1");
        let context = host.context();
        let drawn = ghostex_gx_chat_core::transcript::rows::rows(host.core.state(), &context)
            .into_iter()
            .find_map(|item| match item {
                TranscriptItem::Message { message } => {
                    Some(serde_json::to_value(&message).unwrap())
                }
                _ => None,
            })
            .expect("the core's row");

        let row = SentRow {
            id: "id-1",
            text,
            agent: Some("claude"),
            working,
            on_its_way: false,
            sessions: std::sync::Arc::new(Vec::new()),
        };
        let state = sent_row_state(&row, host.now_ms as i64);
        let at_enter = match sent_row(&state, &context).expect("a row") {
            TranscriptItem::Message { message } => serde_json::to_value(&message).unwrap(),
            other => panic!("a message row, not {other:?}"),
        };
        // Everything a renderer draws is the same; only the row's id differs.
        let mut expected = drawn.clone();
        expected["id"] = at_enter["id"].clone();
        assert_eq!(at_enter, expected, "working: {working}");
        assert_eq!(
            at_enter["queued"] == true,
            working,
            "the play button of a queued message"
        );

        // Once it has waited a moment, the same row with the spinner's `startupDelivery`.
        let waiting = SentRow {
            on_its_way: true,
            ..row
        };
        let state = sent_row_state(&waiting, host.now_ms as i64);
        let TranscriptItem::Message { message } = sent_row(&state, &context).unwrap() else {
            panic!("a message row");
        };
        assert_eq!(message["startupDelivery"]["state"], "sending");
    }
}

/// A message sent while a dialog on the agent's terminal holds its input, with that dialog's card
/// not on screen (answered a moment ago): it is held, says so on its row, and goes by itself the
/// moment the dialog is gone. The silent hold of 11 Nov 03:36 (CDXC:SessionChat 2026-11-11 in
/// `composer/policy.rs` on `hold_words`).
#[test]
fn a_held_message_says_why_on_its_row_and_goes_when_the_hold_ends() {
    let mut host = Host::new();
    host.core.state_mut().session.terminal_notice = Some(json!({
        "kind": "terminalDialog", "severity": "info", "title": "Pick one", "source": "screen",
        "detectedAt": "2026-11-11T01:00:00.000Z",
        "choices": [{ "index": 0, "label": "Yes" }, { "index": 1, "label": "No" }],
    }));
    host.drive(Event::Tick);
    // Its card was answered: no longer drawn, though the agent's screen still shows the dialog.
    let key = host.core.state().questions.active_notice_key.clone();
    assert!(key.is_some(), "the core knows the notice");
    host.core.state_mut().questions.answered_notice_key = key;

    host.send("hello", "id-1");
    assert!(host.out.is_empty(), "held: nothing goes to gxserver");
    assert!(
        host.handed_back().is_empty(),
        "and nothing goes back to the chat box"
    );
    let rows = host.rows();
    assert_eq!(rows.len(), 1, "it shows at once");
    assert_eq!(rows[0].1["state"], "waiting");
    let why = rows[0].1["waitReason"].as_str().unwrap().to_string();
    assert!(why.contains("dialog"), "{why}");
    let document = serde_json::to_value(host.core.document()).unwrap();
    assert_eq!(
        document["sendHeld"],
        why.as_str(),
        "the host's log says what holds it"
    );
    // It stays held however long the dialog stays.
    host.wait(120_000.0);
    assert!(host.out.is_empty());

    // The dialog leaves the agent's screen: the message goes with the very next event.
    host.core.state_mut().session.terminal_notice = None;
    host.drive(Event::Tick);
    assert_eq!(host.out.len(), 1, "released");
    assert_eq!(host.ids(), ["id-1"]);
    let document = serde_json::to_value(host.core.document()).unwrap();
    assert!(document["sendHeld"].is_null());
    host.ok();
    assert!(host.rows()[0].1.is_null());
    assert_eq!(host.delivered.len(), 1, "once");
}

/// Answers collected in the chat box (Settings > Chat, Tapping an answer: Put in chat).
#[test]
fn collected_answers_wait_out_their_unsend_and_go_as_their_copy_would() {
    use ghostex_gx_chat_core::questions::answer_pills::card_pill;
    let card = "<ghostex-page-answers page=\"0123456789abcdef0123456789abcdef\" title=\"Look\">\n\
                {\"Q1\":\"Left\"}\n</ghostex-page-answers>";
    let text = format!(
        "[Merge it?](answering:Q9) Yes, but later\n{}",
        card_pill("Look", card)
    );
    let mut host = Host::new();
    host.core.state_mut().core.answer_tap_in_chat = true;
    let enter = |id: &str| {
        json!({ "type": "send", "text": text, "sendRequestId": id, "unsendMs": 5_000,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } })
    };

    host.act(enter("id-1"));
    let document = serde_json::to_value(host.core.document()).unwrap();
    assert_eq!(document["unsending"].as_array().map(Vec::len), Some(1));
    assert!(host.delivered.is_empty(), "it waits");
    host.act(json!({ "type": "unsend" }));
    host.wait(10_000.0);
    assert!(host.delivered.is_empty(), "taken back, it never goes");

    host.act(enter("id-2"));
    host.wait(5_000.0);
    assert_eq!(host.ids(), ["id-2"]);
    // What gxserver sends if the app closes meanwhile is this very message: the card's answers,
    // not its pill, under the same draft revision.
    let (sent, copy) = (&host.delivered[0].1, host.held.last().expect("a copy"));
    assert_eq!(sent["text"], copy["text"]);
    assert_eq!(sent["draftVersion"], copy["draftVersion"]);
    let words = sent["text"].as_str().unwrap();
    assert!(words.starts_with(card), "{words}");
    assert!(words.ends_with("Yes, but later"), "{words}");
}

/// Queue beside Unsend (Q4063): a message that still waits goes to the agent's queue instead.
mod queue_waiting {
    use super::*;

    const QUEUE: ChatRpcMethod = ChatRpcMethod::QueueSessionChatPrompt;
    const SEND: ChatRpcMethod = ChatRpcMethod::SendSessionChatMessage;

    fn working(on: bool) -> Host {
        let mut host = Host::new();
        host.core.state_mut().session.server_working = on;
        *host.core.state_mut().session.queue_prompts = Some(Vec::new());
        host
    }

    impl Host {
        fn enter(&mut self, id: &str) {
            self.enter_with(id, json!({}));
        }

        fn enter_with(&mut self, id: &str, more: Value) {
            let mut action = json!({ "type": "send", "text": format!("words {id}"),
                "sendRequestId": id, "unsendMs": 5_000,
                "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } });
            for (key, value) in more.as_object().into_iter().flatten() {
                action[key] = value.clone();
            }
            self.act(action);
        }

        fn unsending(&mut self) -> Vec<Value> {
            let document = serde_json::to_value(self.core.document()).unwrap();
            document["unsending"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        }

        /// Whether Queue stands beside each waiting message.
        fn offered(&mut self) -> Vec<bool> {
            let waiting = self.unsending();
            waiting.iter().map(|one| one["canQueue"] == true).collect()
        }

        fn queue_at(&mut self, at: usize) {
            let id = self.unsending()[at]["id"].clone();
            self.act(json!({ "type": "queueWaiting", "messageId": id }));
        }

        /// What went to gxserver, answered as it goes: its method and its id.
        fn went(&mut self) -> Vec<(ChatRpcMethod, String)> {
            while !self.out.is_empty() {
                self.ok();
            }
            let methods = self.delivered.iter().map(|(method, _)| method.clone());
            methods.zip(self.ids()).collect()
        }

        fn back_in_the_box(&self) -> usize {
            self.handed_back().len()
        }
    }

    fn list(went: &[(ChatRpcMethod, &str)]) -> Vec<(ChatRpcMethod, String)> {
        (went.iter())
            .map(|(method, id)| (method.clone(), id.to_string()))
            .collect()
    }

    #[test]
    fn it_is_offered_only_while_the_agent_works_and_then_stays() {
        let mut host = working(false);
        host.enter("a");
        assert_eq!(
            host.offered(),
            [false],
            "a free agent gets the message at once"
        );
        // A thread's report wakes the coordinator inside the wait.
        host.core.state_mut().session.server_working = true;
        host.wait(1_000.0);
        assert_eq!(host.offered(), [true]);
        // The reply ends: a button that goes now would move the others under the pointer.
        host.core.state_mut().session.server_working = false;
        host.wait(1_000.0);
        assert_eq!(host.offered(), [true]);
    }

    #[test]
    fn a_queued_message_goes_to_the_queue_once_and_takes_its_copys_place() {
        let mut host = working(true);
        host.enter_with("a", json!({ "interrupt": true }));
        assert_eq!(host.rows().len(), 1);
        host.queue_at(0);
        assert!(
            host.rows().is_empty(),
            "no bubble: it is a row of the queue"
        );
        assert!(host.unsending().is_empty());
        let call = &host.delivered[0].1;
        assert_eq!(
            call["heldAs"], "unsend-a",
            "gxserver drops its copy in the same step"
        );
        assert!(call.get("interrupt").is_none(), "the agent's turn goes on");
        // Nothing of it is left to go when its time would have been up.
        host.wait(60_000.0);
        assert_eq!(host.went(), list(&[(QUEUE, "a")]));
        assert_eq!(host.back_in_the_box(), 0);
    }

    #[test]
    fn a_press_at_the_last_moment_sends_it_one_way_only() {
        for late in [false, true] {
            let mut host = working(true);
            host.enter("a");
            let id = host.unsending()[0]["id"].clone();
            host.wait(if late { 5_000.0 } else { 4_999.0 });
            host.act(json!({ "type": "queueWaiting", "messageId": id }));
            host.act(json!({ "type": "queueWaiting", "messageId": id }));
            host.wait(60_000.0);
            let way = if late { SEND } else { QUEUE };
            assert_eq!(host.went(), list(&[(way, "a")]));
        }
    }

    #[test]
    fn the_ones_typed_after_it_follow_it_and_the_ones_before_go_first() {
        let mut host = working(true);
        for id in ["a", "b", "c"] {
            host.enter(id);
            host.wait(500.0);
        }
        host.queue_at(1);
        assert!(host.delivered.is_empty(), "they wait behind the first one");
        assert_eq!(host.rows().len(), 1);
        host.wait(5_000.0);
        assert_eq!(
            host.went(),
            list(&[(SEND, "a"), (QUEUE, "b"), (QUEUE, "c")])
        );
    }

    /// The phone's app goes to the background while the queued one still waits behind another.
    #[test]
    fn leaving_the_app_does_not_send_a_queued_one_into_the_running_turn() {
        let mut host = working(true);
        host.enter("a");
        host.enter_with("b", json!({ "interrupt": true }));
        assert_eq!(
            host.held[1]["interrupt"], true,
            "its copy would stop the agent"
        );
        host.act(json!({ "type": "sendWaitingNow", "appLeft": true }));
        assert!(host.delivered.is_empty(), "gxserver has both copies");
        host.queue_at(1);
        host.act(json!({ "type": "sendWaitingNow", "appLeft": true }));
        assert_eq!(host.went(), list(&[(SEND, "a"), (QUEUE, "b")]));
        let (_, queued) = &host.delivered[1];
        assert_eq!(queued["heldAs"], "unsend-b");
        assert!(queued.get("interrupt").is_none());
    }

    #[test]
    fn unsend_on_the_one_before_lets_them_go() {
        let mut host = working(true);
        host.enter("a");
        host.enter("b");
        host.queue_at(1);
        let first = host.unsending()[0]["id"].clone();
        host.act(json!({ "type": "unsend", "messageId": first }));
        host.wait(5_000.0);
        assert_eq!(host.went(), list(&[(QUEUE, "b")]));
    }

    #[test]
    fn the_key_queues_all_of_them_in_order() {
        let mut host = working(true);
        host.enter("a");
        host.enter("b");
        host.act(json!({ "type": "queueWaiting" }));
        assert_eq!(host.went(), list(&[(QUEUE, "a"), (QUEUE, "b")]));
    }

    #[test]
    fn a_picture_still_on_its_way_goes_along() {
        let mut host = working(true);
        host.act(json!({ "type": "attachmentsStarted", "id": "p1" }));
        host.enter("a");
        host.queue_at(0);
        host.wait(20_000.0);
        assert!(host.delivered.is_empty(), "it waits for its picture");
        host.act(json!({ "type": "attachmentsFinished", "id": "p1", "paths": ["/tmp/p.png"] }));
        let text = host.delivered[0].1["text"].as_str().unwrap().to_string();
        assert!(text.contains("/tmp/p.png"), "{text}");
        assert_eq!(host.went(), list(&[(QUEUE, "a")]));
    }

    #[test]
    fn a_lost_connection_repeats_the_queue_call_under_the_same_id() {
        let mut host = working(true);
        host.enter("a");
        host.queue_at(0);
        host.refuse(None, RESET);
        host.wait(120_000.0);
        assert!(host.delivered.len() > 1, "it goes again");
        for (method, id) in host.went() {
            assert_eq!((method, id.as_str()), (QUEUE, "a"));
        }
        assert_eq!(host.back_in_the_box(), 0);
    }

    #[test]
    fn a_computer_without_a_queue_never_offers_it() {
        let mut host = working(true);
        *host.core.state_mut().session.queue_prompts = None;
        host.enter("a");
        assert_eq!(host.offered(), [false]);
        host.act(json!({ "type": "queueWaiting" }));
        host.wait(5_000.0);
        assert_eq!(host.went(), list(&[(SEND, "a")]));
    }
}

/// The countdown stands still while the pointer is on a message or its menu is open.
mod held_countdown {
    use super::*;

    impl Host {
        fn type_in(&mut self, id: &str) {
            self.act(
                json!({ "type": "send", "text": id, "sendRequestId": id, "unsendMs": 5_000,
                "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } }),
            );
        }

        fn reopen(&self) -> Self {
            let mut reopened = Self::new();
            reopened.now_ms = self.now_ms;
            reopened.record.clone_from(&self.record);
            reopened.copies.clone_from(&self.copies);
            reopened.interrupted = self.interrupted;
            reopened.drive(Event::StorageLoaded {
                key: StorageKey {
                    store: "unsend".into(),
                    suffix: reopened.core.state().identity.session_key.clone(),
                },
                value: self.record.clone(),
            });
            reopened
        }

        fn counting(&mut self) -> Vec<Value> {
            let document = serde_json::to_value(self.core.document()).unwrap();
            let waiting = document["unsending"].as_array().cloned();
            waiting.unwrap_or_default()
        }

        fn hold(&mut self, at: usize) {
            let id = self.counting()[at]["id"].clone();
            self.act(json!({ "type": "holdWaiting", "messageId": id, "held": true }));
        }

        fn let_go(&mut self) {
            self.act(json!({ "type": "holdWaiting", "held": false }));
        }

        /// The pointer rests on the message `at` for `seconds`. gxserver must not send meanwhile.
        fn rest_on(&mut self, at: usize, seconds: usize) {
            for _ in 0..seconds {
                self.hold(at);
                self.wait(1_000.0);
                let now = self.now_ms;
                let gone = (self.copies.iter()).find(|(_, goes)| goes.is_some_and(|at| at <= now));
                assert!(gone.is_none(), "gxserver sent a held message: {gone:?}");
            }
        }

        /// gxserver answers everything that left.
        fn sent(&mut self) -> Vec<String> {
            while !self.out.is_empty() {
                self.ok();
            }
            self.ids().iter().map(|id| id.to_string()).collect()
        }

        fn copies_left(&self) -> Vec<&str> {
            let left = self.copies.iter().filter(|(_, goes)| goes.is_some());
            left.map(|(name, _)| name.as_str()).collect()
        }
    }

    #[test]
    fn a_held_message_goes_once_with_the_time_it_had_left() {
        let mut host = Host::new();
        host.type_in("a");
        host.wait(2_000.0);
        host.rest_on(0, 90);
        assert!(host.sent().is_empty(), "it is held");
        assert_eq!(host.counting()[0]["heldMs"], 3_000);
        assert!(host.copies_left().is_empty());
        host.let_go();
        assert!(host.counting()[0]["heldMs"].is_null());
        assert_eq!(
            host.copies_left(),
            ["unsend-a-2"],
            "a closed app still sends it"
        );
        host.wait(2_999.0);
        assert!(host.sent().is_empty());
        host.wait(1.0);
        assert_eq!(host.sent(), ["a"]);
        assert_eq!(host.delivered[0].1["heldAs"], "unsend-a-2");
        host.wait(60_000.0);
        assert_eq!(host.sent(), ["a"]);
        assert!(host.copies_left().is_empty());
    }

    #[test]
    fn a_pointer_that_only_passes_over_it_keeps_the_copy() {
        let mut host = Host::new();
        host.type_in("a");
        host.hold(0);
        host.wait(300.0);
        host.let_go();
        assert_eq!(host.copies_left(), ["unsend-a"]);
        host.wait(4_999.0);
        assert!(host.sent().is_empty());
        host.wait(1.0);
        assert_eq!(host.sent(), ["a"]);
        assert_eq!(host.delivered[0].1["heldAs"], "unsend-a");
    }

    #[test]
    fn the_ones_typed_after_it_wait_with_it_and_the_ones_before_go() {
        let mut host = Host::new();
        for id in ["a", "b", "c"] {
            host.type_in(id);
            host.wait(500.0);
        }
        host.rest_on(1, 4);
        // Typed while another is held: it can't overtake that one.
        host.type_in("d");
        host.rest_on(0, 20);
        assert_eq!(host.sent(), ["a"]);
        host.let_go();
        host.wait(5_000.0);
        assert_eq!(host.sent(), ["a", "b", "c", "d"]);
        host.wait(60_000.0);
        assert_eq!(host.sent(), ["a", "b", "c", "d"]);
        assert!(host.copies_left().is_empty());
    }

    #[test]
    fn a_window_that_is_gone_does_not_hold_it_for_good() {
        let mut host = Host::new();
        host.type_in("a");
        host.rest_on(0, 10);
        host.wait(7_000.0);
        assert_eq!(host.sent(), ["a"]);
    }

    #[test]
    fn every_button_works_on_a_held_message() {
        for (press, went) in [("sendWaitingNow", 1), ("unsend", 0), ("queueWaiting", 1)] {
            let mut host = Host::new();
            host.core.state_mut().session.server_working = true;
            *host.core.state_mut().session.queue_prompts = Some(Vec::new());
            host.type_in("a");
            host.rest_on(0, 8);
            let id = host.counting()[0]["id"].clone();
            host.act(json!({ "type": press, "messageId": id }));
            host.let_go();
            assert_eq!(host.sent().len(), went, "{press}");
            host.wait(60_000.0);
            assert_eq!(host.sent().len(), went, "{press}, once");
            assert!(host.copies_left().is_empty(), "{press}");
        }
    }

    #[test]
    fn queue_and_pause_puts_it_into_the_queue_paused() {
        for working in [false, true] {
            let mut host = Host::new();
            host.core.state_mut().session.server_working = working;
            host.core.state_mut().session.queue_paused = true;
            *host.core.state_mut().session.queue_prompts = Some(Vec::new());
            host.type_in("a");
            host.type_in("b");
            host.rest_on(0, 5);
            assert_eq!(host.counting()[0]["canQueuePaused"], true);
            let id = host.counting()[0]["id"].clone();
            host.act(json!({ "type": "queueWaiting", "messageId": id, "paused": true }));
            host.let_go();
            assert_eq!(host.delivered.len(), 1);
            let (method, call) = &host.delivered[0];
            assert_eq!(*method, ChatRpcMethod::QueueSessionChatPrompt);
            assert_eq!(call["paused"], true, "{call}");
            assert_eq!(host.counting().len(), 1, "the other keeps its wait");
            host.wait(5_000.0);
            assert_eq!(host.sent(), ["a", "b"]);
            assert_eq!(
                host.delivered[1].0,
                ChatRpcMethod::SendSessionChatMessage,
                "and goes to the agent"
            );
            host.wait(60_000.0);
            assert_eq!(host.sent(), ["a", "b"]);
            assert_eq!(host.copies_left(), [""; 0]);
        }
    }

    #[test]
    fn replies_after_six_seconds_settle_both_cancel_and_check() {
        let mut host = Host::new();
        host.type_in("a");
        host.hold(0);
        host.delay_ms = 6_000.0;
        let id = host.counting()[0]["id"].clone();
        host.act(json!({"type":"unsend","messageId":id}));
        host.let_go();
        for second in 1..=11 {
            host.wait(1_000.0);
            if second == 6 {
                assert_eq!(host.checks.len(), 1, "the first cancel reply counted");
            }
            assert_eq!(
                host.returned_drafts, 0,
                "a late cancel cannot answer a check"
            );
        }
        host.wait(1_000.0);
        assert_eq!(host.returned_drafts, 1, "the first check reply counted");
        assert!(host.counting().is_empty());
        host.wait(6_000.0);
        assert_eq!(
            host.returned_drafts, 1,
            "a stale check cannot restore twice"
        );
        assert!(host.delivered.is_empty());
    }

    fn check_warning(host: &mut Host, masked: bool) -> String {
        let rows = host.rows();
        assert_eq!(rows.len(), 1);
        let id = rows[0].1["promptId"].as_str().unwrap();
        let card = &host.core.document().delivery_cards[id];
        assert_eq!(card["title"], "Delivery uncertain");
        assert_eq!(card["level"], "needs");
        let sentence = card["sentence"].as_str().unwrap();
        assert!(sentence.contains("Check the chat"));
        assert_eq!(sentence.contains("hidden"), masked);
        let offers_retry = |list: &str| {
            card[list]
                .as_array()
                .unwrap()
                .iter()
                .any(|button| button["id"] == "retry")
        };
        assert!(!offers_retry("buttons"));
        assert_eq!(offers_retry("menu"), !masked);
        id.to_string()
    }

    #[test]
    fn masked_uncertainty_survives_reopening_without_retry_or_the_original_words() {
        let mut host = Host::new();
        let synthetic = ["ghp_", "Invented707", "Marker123456789"].concat();
        host.act(
            json!({"type":"send", "text":format!("Check {synthetic}"), "sendRequestId":"a",
            "unsendMs":5000, "draftVersion":{"draftId":"d","revision":1}}),
        );
        host.hold(0);
        host.unreachable = true;
        host.act(json!({"type":"unsend"}));
        host.wait(10_000.0);
        host.copies.clear();
        host.interrupted = true;
        host.unreachable = false;
        let mut before = host.reopen();
        host.wait(6_000.0);
        check_warning(&mut host, false);
        let saved = host.record.as_ref().unwrap();
        assert!(!saved.contains(&synthetic));
        assert!(saved.contains("[key removed]"));
        let mut after = host.reopen();
        for chat in [&mut before, &mut after] {
            chat.wait(6_000.0);
            let id = check_warning(chat, true);
            assert_eq!(chat.returned_drafts, 0);
            chat.act(json!({"type":"retryQueue","promptId":id}));
            assert!(chat.delivered.is_empty());
            let mut again = chat.reopen();
            check_warning(&mut again, true);
            assert_eq!(again.returned_drafts, 0);
            assert!(again.checks.is_empty());
        }
    }

    #[test]
    fn an_interrupted_delivery_never_looks_like_a_safe_unsend_even_after_reopening() {
        let mut host = Host::new();
        // This placeholder was typed literally. It must not disable Retry on reopening.
        host.act(
            json!({"type":"send", "text":"Explain [key removed]", "sendRequestId":"a",
            "unsendMs":5000, "draftVersion":{"draftId":"d","revision":1}}),
        );
        host.hold(0);
        host.unreachable = true;
        let id = host.counting()[0]["id"].clone();
        host.act(json!({"type":"unsend","messageId":id}));
        host.wait(10_000.0);
        // The server typed the message and restarted without recording its result.
        host.copies.clear();
        host.interrupted = true;
        host.unreachable = false;
        let mut reopened = host.reopen();
        for chat in [&mut host, &mut reopened] {
            chat.wait(6_000.0);
            assert!(chat.counting().is_empty());
            assert_eq!(chat.returned_drafts, 0);
            assert!(chat.delivered.is_empty());
            let id = check_warning(chat, false);
            let mut again = chat.reopen();
            assert_eq!(check_warning(&mut again, false), id);
            assert_eq!(again.returned_drafts, 0);
        }
    }

    #[test]
    fn the_original_copy_is_checked_after_a_disconnect_during_hover() {
        for action in ["unsend", "queueWaiting", "holdWaiting"] {
            let mut host = Host::new();
            host.core.state_mut().session.queue_paused = true;
            *host.core.state_mut().session.queue_prompts = Some(Vec::new());
            host.type_in("a");
            host.unreachable = true;
            for _ in 0..4 {
                host.hold(0);
                host.wait(1_000.0);
            }
            let id = host.counting()[0]["id"].clone();
            host.act(json!({"type":action,"messageId":id,"paused":true,"held":true}));
            host.wait(7_000.0);
            assert!(
                !host.notices.is_empty(),
                "the user must hear about the lost cancel"
            );
            assert_eq!(host.returned_drafts, 0);
            assert_eq!(host.held.len(), 1);
            let record: Value = serde_json::from_str(host.record.as_ref().unwrap()).unwrap();
            assert_eq!(record[0]["copy"], "unsend-a");
            host.unreachable = false;
            host.wait(5_000.0);
            assert!(host.counting().is_empty());
            assert!(host.delivered.is_empty(), "the server already sent it");
            assert_eq!(host.returned_drafts, 0);
            assert_eq!(host.checks[0]["holdId"], "unsend-a");
            assert_eq!(host.checks[0]["sendRequestId"], "a");
            assert!(host.notices.last().unwrap().contains("already"));
        }
    }

    #[test]
    fn an_unanswered_cancel_cannot_race_a_paused_queue_or_draft() {
        for action in ["unsend", "queueWaiting"] {
            let mut host = Host::new();
            host.core.state_mut().session.queue_paused = true;
            *host.core.state_mut().session.queue_prompts = Some(Vec::new());
            host.type_in("a");
            host.hold(0);
            host.unreachable = true;
            let id = host.counting()[0]["id"].clone();
            host.act(json!({"type":action,"messageId":id,"paused":true}));
            host.let_go();
            assert!(host.delivered.is_empty());
            assert_eq!(host.returned_drafts, 0);
            host.unreachable = false;
            host.wait(1_000.0);
            assert!(host.copies_left().is_empty());
            if action == "unsend" {
                assert_eq!(host.returned_drafts, 1);
            } else {
                assert_eq!(host.delivered[0].1["paused"], true);
            }
        }
    }

    #[test]
    fn reopening_while_the_replacement_is_live_does_not_give_the_draft_back() {
        let mut host = Host::new();
        host.type_in("a");
        host.rest_on(0, 12);
        host.let_go();
        let copies = host.copies.clone();
        host.wait(5_000.0);
        assert_eq!(host.out.len(), 1);
        // Lose the real request before it reaches the server.
        host.copies = copies;
        let mut reopened = host.reopen();
        reopened.wait(500.0);
        assert!(reopened.checks.is_empty());
        reopened.wait(4_000.0);
        assert_eq!(reopened.checks[0]["holdId"], "unsend-a-2");
        assert_eq!(reopened.returned_drafts, 0);
    }

    #[test]
    fn paused_retry_survives_reopening_and_a_new_delivery_id() {
        for unknown in [false, true] {
            let mut host = Host::new();
            host.core.state_mut().session.queue_paused = true;
            *host.core.state_mut().session.queue_prompts = Some(Vec::new());
            host.type_in("a");
            host.rest_on(0, 6);
            let id = host.counting()[0]["id"].clone();
            host.act(json!({"type":"queueWaiting","messageId":id,"paused":true}));
            host.core.state_mut().session.computer.computer =
                Some(ghostex_gx_chat_core::session::computer::SessionComputer {
                    remote: true,
                    ..Default::default()
                });
            host.refuse(
                Some(if unknown {
                    "sendOutcomeUnknown"
                } else {
                    "computerUnreachable"
                }),
                "Offline",
            );
            let mut reopened = host.reopen();
            reopened.core.state_mut().session.queue_paused = true;
            *reopened.core.state_mut().session.queue_prompts = Some(Vec::new());
            let prompt = reopened.rows()[0].1["promptId"].clone();
            reopened.act(json!({"type":"retryQueue","promptId":prompt}));
            assert_eq!(reopened.out[0].1, ChatRpcMethod::QueueSessionChatPrompt);
            assert_eq!(reopened.out[0].2["paused"], true);
            assert_eq!(reopened.out[0].2["sendRequestId"] != "a", unknown);
        }
    }

    #[test]
    fn backgrounding_does_not_send_through_an_open_phone_menu() {
        let mut host = Host::new();
        host.type_in("a");
        host.hold(0);
        host.act(json!({"type":"sendWaitingNow","appLeft":true}));
        host.drive(Event::Visibility { shown: false });
        host.wait(60_000.0);
        assert!(host.copies_left().is_empty());
        assert!(host.delivered.is_empty());
        host.drive(Event::Visibility { shown: true });
        host.let_go();
        host.wait(5_000.0);
        assert_eq!(host.sent(), ["a"]);
    }

    #[test]
    fn a_computer_that_cannot_pause_does_not_offer_it() {
        let mut host = Host::new();
        *host.core.state_mut().session.queue_prompts = Some(Vec::new());
        host.type_in("a");
        assert!(host.counting()[0].get("canQueuePaused").is_none());
    }
}

/// Settings > Chat > Send right away with Cmd+Enter: such a message carries no wait. It takes the
/// ones still waiting out their Unsend along, ahead of it, and each goes once.
#[test]
fn a_message_that_skips_unsend_goes_at_once_after_the_ones_that_wait_and_each_goes_once() {
    let mut host = Host::new();
    let enter = |id: &str, unsend_ms: u64| {
        json!({ "type": "send", "text": id, "sendRequestId": id, "unsendMs": unsend_ms,
            "draftVersion": { "draftId": format!("draft-{id}"), "revision": 1 } })
    };

    host.act(enter("alone", 0));
    assert_eq!(
        host.ids(),
        ["alone"],
        "nothing waits: it leaves with the key"
    );
    host.ok();

    host.act(enter("waits", 5_000));
    assert_eq!(host.ids(), ["alone"], "Enter still waits");
    host.act(enter("skips", 0));
    // The same press reaching the core twice is still one message.
    host.act(enter("skips", 0));
    for _ in 0..4 {
        host.wait(0.0);
        if !host.out.is_empty() {
            host.ok();
        }
    }
    assert_eq!(host.ids(), ["alone", "waits", "skips"], "in order, no wait");

    host.wait(60_000.0);
    assert_eq!(host.ids(), ["alone", "waits", "skips"], "and never again");
    assert!(host.handed_back().is_empty(), "none came back as unsent");
}
