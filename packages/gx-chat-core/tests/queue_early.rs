//! Pause, Edit, Send now and Delete on a message that was queued a moment ago: they are there from
//! the first frame, and a message pressed away or paused before gxserver had it never reaches the
//! agent (`composer/queue_early.rs`). gxserver is a stand-in whose answers the test hands out.

use ghostex_gx_chat_core::composer::document::queue;
use ghostex_gx_chat_core::composer::side_chat::starts_side_chat;
use ghostex_gx_chat_core::composer::upload_tokens::{strip_upload_tokens, upload_path};
use ghostex_gx_chat_core::{
    ChatContext, ChatCore, ChatRpcMethod, Effect, Event, QueuedPrompt, RpcOutcome, StorageKey,
    UserAction,
};
use serde_json::{json, Value};

struct Host {
    core: ChatCore,
    turn: u128,
    /// Calls gxserver has not answered: (request, method, params).
    out: Vec<(u64, ChatRpcMethod, Value)>,
    /// The draft save ahead of the queue call waits too.
    slow_draft: bool,
    toasts: Vec<String>,
    host_actions: Vec<(String, Value)>,
}

fn row(id: &str, text: &str, paused: bool) -> Value {
    json!({ "id": id, "text": text, "startupSend": false, "state": "queued", "paused": paused,
        "createdAt": "2026-12-30T10:00:00.000Z", "updatedAt": "2026-12-30T10:00:00.000Z" })
}

impl Host {
    fn new(rows: Vec<Value>) -> Self {
        let mut core = ChatCore::new();
        core.state_mut().session.agent = Some("claude".into());
        core.state_mut().core.controller_started = true;
        *core.state_mut().session.queue_prompts = Some(rows);
        Self {
            core,
            turn: 0,
            out: Vec::new(),
            slow_draft: false,
            toasts: Vec::new(),
            host_actions: Vec::new(),
        }
    }

    fn context(&mut self) -> ChatContext {
        self.turn += 1;
        ChatContext {
            now_ms: 1_798_600_000_000.0,
            ..Default::default()
        }
        .with_random_ids([0x1000 + self.turn, 0x2000 + self.turn])
    }

    fn drive(&mut self, event: Event) {
        let mut events = vec![event];
        while let Some(event) = events.pop() {
            let context = self.context();
            for effect in self.core.handle(event, context) {
                match effect {
                    Effect::WriteStorage { key, .. } => {
                        events.push(Event::StorageWritten { key, error: None });
                    }
                    Effect::FlushStorage { store } => events.push(Event::StorageWritten {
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
                    } => {
                        let answers = match method {
                            ChatRpcMethod::QueueSessionChatPrompt
                            | ChatRpcMethod::UpdateSessionChatQueuedPrompt
                            | ChatRpcMethod::RemoveSessionChatQueuedPrompt
                            | ChatRpcMethod::SendSessionChatQueuedPrompt => false,
                            ChatRpcMethod::SetSessionChatDraft => !self.slow_draft,
                            _ => true,
                        };
                        if answers {
                            events.push(Event::RpcSettled {
                                request_id,
                                outcome: Box::new(RpcOutcome::Ok {
                                    result: if method == ChatRpcMethod::HoldSessionChatAnswer
                                        && params["op"] == "cancel"
                                    {
                                        json!({"cancelled":true,"sent":false})
                                    } else {
                                        json!({})
                                    },
                                }),
                            });
                        } else {
                            self.out.push((request_id, method, *params));
                        }
                    }
                    Effect::Toast { message, .. } => self.toasts.push(message),
                    Effect::HostAction { action, params } => {
                        self.host_actions.push((action, *params));
                    }
                    _ => {}
                }
            }
        }
    }

    fn act(&mut self, action: Value) {
        let action: UserAction = serde_json::from_value(action).expect("the action parses");
        self.drive(Event::Action(Box::new(action)));
    }

    fn queue(&mut self, text: &str) {
        self.act(
            json!({ "type": "queue", "text": text, "sendRequestId": "m1",
            "draftVersion": { "draftId": "d1", "revision": 1 } }),
        );
    }

    fn rows(&mut self) -> Vec<QueuedPrompt> {
        queue(self.core.state_mut()).prompts
    }

    /// The row of the message that was just queued.
    fn new_row(&mut self) -> QueuedPrompt {
        let mut rows = self.rows().into_iter().filter(|row| row.key == "m1");
        rows.next().expect("its row")
    }

    fn press(&mut self, kind: &str, more: Value) {
        let mut action = json!({ "type": kind, "promptId": self.new_row().id });
        for (key, value) in more.as_object().into_iter().flatten() {
            action[key] = value.clone();
        }
        self.act(action);
    }

    /// The params of the oldest unanswered call of `method`.
    fn call(&self, method: ChatRpcMethod) -> Option<&Value> {
        let mut calls = self.out.iter().filter(|(_, own, _)| *own == method);
        calls.next().map(|(_, _, params)| params)
    }

    fn answer(&mut self, method: ChatRpcMethod, outcome: RpcOutcome) {
        let at = self.out.iter().position(|(_, own, _)| *own == method);
        let (request_id, ..) = self.out.remove(at.expect("the call is out"));
        self.drive(Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        });
    }

    /// gxserver has the message, as row `q1` of `rows`.
    fn queued(&mut self, version: u64, rows: Vec<Value>) {
        let result = json!({ "prompt": row("q1", "note", false), "queue": rows,
            "queueVersion": version });
        self.answer(
            ChatRpcMethod::QueueSessionChatPrompt,
            RpcOutcome::Ok { result },
        );
    }
}

fn refused(message: &str) -> RpcOutcome {
    RpcOutcome::Err {
        code: Some("badRequest".into()),
        message: message.into(),
        endpoint: None,
    }
}

const PAUSE: ChatRpcMethod = ChatRpcMethod::UpdateSessionChatQueuedPrompt;
const REMOVE: ChatRpcMethod = ChatRpcMethod::RemoveSessionChatQueuedPrompt;
const QUEUE: ChatRpcMethod = ChatRpcMethod::QueueSessionChatPrompt;

#[test]
fn a_new_row_has_its_buttons_and_its_place_from_the_first_frame() {
    let mut host = Host::new(vec![row("a", "next", false), row("p", "aside", true)]);
    host.slow_draft = true;
    host.queue("note");
    let first = host.new_row();
    assert!(first.can_pause && !first.busy);
    let keys =
        |host: &mut Host| -> Vec<String> { host.rows().into_iter().map(|row| row.key).collect() };
    assert_eq!(keys(&mut host), ["a", "m1", "p"], "ahead of the paused one");
    host.answer(
        ChatRpcMethod::SetSessionChatDraft,
        RpcOutcome::Ok { result: json!({}) },
    );
    host.queued(
        1,
        vec![
            row("a", "next", false),
            row("q1", "note", false),
            row("p", "aside", true),
        ],
    );
    assert_eq!(keys(&mut host), ["a", "m1", "p"], "the same row");
    let now = host.new_row();
    assert_eq!(now.id, "q1");
    assert!(now.can_pause && !now.busy && !now.arriving);
}

/// The message has not left yet: its own call says that it is paused.
#[test]
fn paused_before_it_left_it_is_queued_paused() {
    let mut host = Host::new(Vec::new());
    host.slow_draft = true;
    host.queue("note");
    host.press("pauseQueue", json!({ "paused": true }));
    let shown = host.new_row();
    assert_eq!(shown.paused.value(), Some(&true));
    assert_eq!(shown.wait_label.value().map(String::as_str), Some("Paused"));
    assert!(shown.wait_reason.value().is_some());
    host.answer(
        ChatRpcMethod::SetSessionChatDraft,
        RpcOutcome::Ok { result: json!({}) },
    );
    assert_eq!(host.call(QUEUE).expect("it leaves")["paused"], true);
    assert!(host.call(PAUSE).is_none());
    host.queued(1, vec![row("q1", "note", true)]);
    assert_eq!(host.new_row().paused.value(), Some(&true));
    assert!(host.out.is_empty(), "nothing more to say");
}

/// The message is on its way: a call named by it follows at once, not when gxserver has answered.
#[test]
fn paused_on_its_way_the_pause_follows_it() {
    let mut host = Host::new(Vec::new());
    host.queue("note");
    assert!(host.call(QUEUE).expect("it left").get("paused").is_none());
    host.press("pauseQueue", json!({ "paused": true }));
    assert_eq!(
        host.call(PAUSE),
        Some(&json!({ "sendRequestId": "m1", "paused": true }))
    );
    host.queued(1, vec![row("q1", "note", false)]);
    assert_eq!(host.new_row().paused.value(), Some(&true), "still shown");
    let result = json!({ "queue": [row("q1", "note", true)], "queueVersion": 2 });
    host.answer(PAUSE, RpcOutcome::Ok { result });
    assert_eq!(host.new_row().paused.value(), Some(&true));
    assert!(host.out.is_empty());
}

/// An older gxserver knows no such call: the row is paused as soon as there is one.
#[test]
fn an_older_gxserver_pauses_the_row_once_it_has_one() {
    let mut host = Host::new(Vec::new());
    host.queue("note");
    host.press("pauseQueue", json!({ "paused": true }));
    host.answer(PAUSE, refused("promptId is required."));
    assert!(host.core.state_mut().core.operation_error.is_none());
    host.queued(1, vec![row("q1", "note", false)]);
    assert_eq!(
        host.call(PAUSE),
        Some(&json!({ "promptId": "q1", "paused": true }))
    );
    assert_eq!(host.new_row().paused.value(), Some(&true));
}

#[test]
fn a_pause_that_came_too_late_says_so() {
    let mut host = Host::new(Vec::new());
    host.queue("note");
    host.press("pauseQueue", json!({ "paused": true }));
    host.queued(1, vec![row("q1", "note", false)]);
    let result = json!({ "queue": [], "queueVersion": 3 });
    host.answer(PAUSE, RpcOutcome::Ok { result });
    assert!(host.rows().is_empty());
    assert_eq!(
        host.toasts,
        ["Too late to pause. The agent already has this message."]
    );
}

#[test]
fn deleted_on_its_way_it_is_held_and_then_removed() {
    let mut host = Host::new(Vec::new());
    host.slow_draft = true;
    host.queue("note");
    host.press("removeQueue", json!({}));
    assert!(host.rows().is_empty(), "gone on the press");
    host.answer(
        ChatRpcMethod::SetSessionChatDraft,
        RpcOutcome::Ok { result: json!({}) },
    );
    assert_eq!(host.call(QUEUE).expect("it leaves")["paused"], true);
    host.queued(1, vec![row("q1", "note", true)]);
    assert!(host.rows().is_empty());
    assert_eq!(host.call(REMOVE).expect("removed")["promptId"], "q1");
}

#[test]
fn edited_on_its_way_its_words_come_back() {
    let mut host = Host::new(Vec::new());
    host.queue("note");
    host.press("removeQueue", json!({ "edit": true }));
    assert_eq!(host.call(PAUSE).expect("held")["paused"], true);
    host.queued(1, vec![row("q1", "note", false)]);
    let result = json!({ "queue": [row("q1", "note", true)], "queueVersion": 2 });
    host.answer(PAUSE, RpcOutcome::Ok { result });
    let remove = host.call(REMOVE).expect("taken out").clone();
    assert_eq!(remove["promptId"], "q1");
    assert_eq!(remove["edit"], true);
}

/// The last press counts, and gxserver hears of the change.
#[test]
fn paused_and_resumed_it_waits_its_turn() {
    let mut host = Host::new(Vec::new());
    host.queue("note");
    host.press("pauseQueue", json!({ "paused": true }));
    host.press("pauseQueue", json!({ "paused": false }));
    let told: Vec<&Value> = (host.out.iter())
        .filter(|(_, method, _)| *method == PAUSE)
        .map(|(_, _, params)| &params["paused"])
        .collect();
    assert_eq!(told, [true, false]);
    assert_eq!(host.new_row().paused.value(), Some(&false));
}
/// Refused for good, it stays as Not sent; its Retry still queues it paused.
#[test]
fn a_paused_message_that_was_not_queued_is_retried_paused() {
    let mut host = Host::new(Vec::new());
    host.queue("note");
    host.press("pauseQueue", json!({ "paused": true }));
    host.answer(PAUSE, refused("promptId is required."));
    host.answer(QUEUE, refused("200 messages are already waiting."));
    let echo = host.core.state_mut().composer.unsent[0].echo.id.clone();
    host.act(json!({ "type": "retryQueue", "promptId": format!("unsent:{echo}") }));
    assert_eq!(host.call(QUEUE).expect("again")["paused"], true);
}

/// With Unsend on it waits here first, with the same buttons.
#[test]
fn paused_while_it_can_be_unsent_it_leaves_paused() {
    let mut host = Host::new(Vec::new());
    host.act(
        json!({ "type": "queue", "text": "note", "sendRequestId": "m1", "unsendMs": 5000,
        "draftVersion": { "draftId": "d1", "revision": 1 } }),
    );
    assert!(host.new_row().id.starts_with("unsending:"));
    assert!(host.new_row().can_pause);
    host.press("pauseQueue", json!({ "paused": true }));
    let call = host.call(QUEUE).expect("it leaves now").clone();
    assert_eq!(call["paused"], true);
    assert!(call.get("heldAs").is_none(), "its copy was dropped");
    assert_eq!(host.new_row().paused.value(), Some(&true));
}

/// A message that waits for its picture, paused meanwhile.
fn paused_with_its_picture_on_its_way() -> Host {
    let mut host = Host::new(Vec::new());
    host.act(json!({ "type": "attachmentsStarted", "id": "p1" }));
    host.act(
        json!({ "type": "queue", "text": "note", "sendRequestId": "m1", "unsendMs": 5000,
        "draftVersion": { "draftId": "d1", "revision": 1 } }),
    );
    host.press("pauseQueue", json!({ "paused": true }));
    let row = host.new_row();
    assert!(row.id.starts_with("unsending:"), "it waits for the picture");
    assert_eq!(row.paused.value(), Some(&true));
    host
}

fn picture_lands(host: &mut Host) {
    host.act(json!({ "type": "attachmentsFinished", "id": "p1", "paths": ["/tmp/p.png"] }));
}

#[test]
fn a_pause_holds_until_the_picture_is_in() {
    let mut host = paused_with_its_picture_on_its_way();
    // The phone goes to the background: that is no press on the message.
    host.act(json!({ "type": "sendWaitingNow", "appLeft": true }));
    picture_lands(&mut host);
    assert_eq!(host.call(QUEUE).expect("it leaves")["paused"], true);
}

#[test]
fn resumed_before_its_picture_is_in_it_waits_its_turn() {
    let mut host = paused_with_its_picture_on_its_way();
    host.press("pauseQueue", json!({ "paused": false }));
    assert_ne!(host.new_row().paused.value(), Some(&true));
    picture_lands(&mut host);
    assert!(host.call(QUEUE).expect("it leaves").get("paused").is_none());
}

#[test]
fn send_now_ends_its_pause_before_the_picture_is_in() {
    let mut host = paused_with_its_picture_on_its_way();
    host.press("sendQueue", json!({}));
    picture_lands(&mut host);
    assert!(host.call(QUEUE).expect("it leaves").get("paused").is_none());
}

/// Its place is not known until gxserver has answered, so nothing moves and nothing is remembered.
#[test]
fn a_message_dropped_on_one_that_is_on_its_way_stays() {
    let mut host = Host::new(vec![row("a", "next", false), row("b", "then", false)]);
    host.queue("note");
    let target = host.new_row().id;
    assert!(target.starts_with("queueing:"));
    let calls = host.out.len();
    host.act(json!({ "type": "moveQueue", "promptId": "a", "targetId": target }));
    assert_eq!(host.out.len(), calls);
    let presses = &host.core.state_mut().extras.panels.queueing_presses;
    assert!(presses.is_empty());
}

/// Stash (Q3826): queues directly as paused on the first frame, skips Unsend, and sends
/// `paused: true` on `QueueSessionChatPrompt`.
#[test]
fn stashing_queues_paused_on_first_frame_and_skips_unsend() {
    let mut host = Host::new(Vec::new());
    host.core.state_mut().session.queue_paused = true;
    assert!(queue(host.core.state()).capabilities.can_stash);
    host.act(json!({
        "type": "queue",
        "paused": true,
        "text": "check later",
        "sendRequestId": "m1",
        "unsendMs": 5000,
        "draftVersion": { "draftId": "d1", "revision": 1 }
    }));
    let shown = host.new_row();
    assert!(
        shown.id.starts_with("queueing:"),
        "skips Unsend even when unsendMs > 0"
    );
    assert_eq!(shown.paused.value(), Some(&true));
    assert_eq!(shown.wait_label.value().map(String::as_str), Some("Paused"));
    let call = host.call(QUEUE).expect("queues right away");
    assert_eq!(call["paused"], true);
    assert_eq!(call["text"], "check later");
}

/// The computer refuses the message's first id because an earlier copy was taken back, and the same
/// words go under another one: what was stashed or paused stays paused there, or the agent gets it.
#[test]
fn a_paused_message_stays_paused_when_it_goes_under_another_id() {
    for stashed in [true, false] {
        let mut host = Host::new(Vec::new());
        host.core.state_mut().session.queue_paused = true;
        host.slow_draft = !stashed;
        host.act(
            json!({ "type": "queue", "paused": stashed, "text": "check later",
            "sendRequestId": "m1", "draftVersion": { "draftId": "d1", "revision": 1 } }),
        );
        if !stashed {
            host.press("pauseQueue", json!({ "paused": true }));
            host.answer(
                ChatRpcMethod::SetSessionChatDraft,
                RpcOutcome::Ok { result: json!({}) },
            );
        }
        assert_eq!(host.call(QUEUE).expect("it leaves")["paused"], true);
        host.answer(
            QUEUE,
            RpcOutcome::Err {
                code: Some("sendTakenBack".into()),
                message: "none".into(),
                endpoint: None,
            },
        );
        let again = host.call(QUEUE).expect("it goes again").clone();
        assert!(!["", "m1"].contains(&again["sendRequestId"].as_str().unwrap_or("")));
        assert_eq!(again["paused"], true, "stashed: {stashed}");
        let shown = host.rows();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].paused.value(), Some(&true));
    }
}

/// Side chat messages never reach the main agent, which Resume or Send now on a stashed one would
/// do: Stash says no, and the words stay in the chat box.
#[test]
fn stashing_a_side_chat_message_is_refused_and_leaves_it_in_the_box() {
    let uploading = format!("[Image #1]({}) /btw check later", upload_path(1));
    for text in ["/btw check later", "/side check later", uploading.as_str()] {
        let mut host = Host::new(Vec::new());
        host.core.state_mut().session.queue_paused = true;
        let (words, _) = strip_upload_tokens(text);
        assert!(starts_side_chat(host.core.state(), &words), "{text}");
        host.act(json!({
            "type": "queue",
            "paused": true,
            "text": text,
            "sendRequestId": "m1",
            "unsendMs": 0,
            "draftVersion": { "draftId": "d1", "revision": 1 }
        }));
        assert!(host.out.is_empty(), "nothing leaves: {:?}", host.out);
        assert!(host.rows().is_empty());
        assert_eq!(
            host.toasts,
            ["Side chats can't be stashed. Send the message instead."]
        );
        assert!(host
            .host_actions
            .iter()
            .any(|(action, params)| action == "submissionFailed" && params["text"] == text));
    }
}

/// Against an older gxserver (`queue_paused == false`), Stash refuses instead of risking delivery
/// to an idle agent.
#[test]
fn stashing_against_older_server_refuses_and_restores_draft() {
    let mut host = Host::new(Vec::new());
    assert!(!queue(host.core.state()).capabilities.can_stash);
    host.act(json!({
        "type": "queue",
        "paused": true,
        "text": "keep aside",
        "sendRequestId": "s1",
        "draftVersion": { "draftId": "d1", "revision": 1 }
    }));
    assert!(host.call(QUEUE).is_none());
    assert!(host
        .host_actions
        .iter()
        .any(|(action, params)| action == "submissionFailed" && params["text"] == "keep aside"));
}

/// On a server with `queue_paused`, Edit on a row carrying `imagePaths` restores both text and
/// `[Image #N](path)` pills into the chat box; on an older server it still refuses cleanly.
#[test]
fn editing_a_row_with_pictures_restores_them_into_the_chat_box() {
    let mut row_with_pic = row("q1", "look at this", true);
    row_with_pic["imagePaths"] = json!(["/tmp/i/queued/q1/1-shot.png"]);

    // Older server refuses without deleting the row.
    let mut old = Host::new(vec![row_with_pic.clone()]);
    old.act(json!({ "type": "removeQueue", "promptId": "q1", "edit": true }));
    assert!(old.call(REMOVE).is_none());

    // Newer server removes with `edit: true` and returns the kept image path; core appends it.
    let mut host = Host::new(vec![row_with_pic]);
    host.core.state_mut().session.queue_paused = true;
    host.act(json!({ "type": "removeQueue", "promptId": "q1", "edit": true }));
    let remove = host.call(REMOVE).expect("remove called").clone();
    assert_eq!(remove["edit"], true);
    let mut restored_text = None;
    let index = host.out.iter().position(|(_, m, _)| *m == REMOVE).unwrap();
    let (request_id, _, _) = host.out.remove(index);
    let result = json!({
        "queue": [],
        "queueVersion": 2,
        "prompt": {
            "id": "q1",
            "text": "look at this",
            "imagePaths": ["/tmp/i/returned/q1/1-shot.png"]
        }
    });
    let mut events = vec![Event::RpcSettled {
        request_id,
        outcome: Box::new(RpcOutcome::Ok { result }),
    }];
    while let Some(event) = events.pop() {
        let context = host.context();
        for effect in host.core.handle(event, context) {
            match effect {
                Effect::SendRpc {
                    request_id,
                    method: ChatRpcMethod::ReadNativeComposer,
                    ..
                } => {
                    events.push(Event::RpcSettled {
                        request_id,
                        outcome: Box::new(RpcOutcome::Ok { result: json!("") }),
                    });
                }
                Effect::SetComposerText { content, .. } => {
                    restored_text = Some(content);
                }
                _ => {}
            }
        }
    }
    let content = restored_text.expect("restored into composer");
    assert!(content.contains("look at this"), "{content}");
    assert!(
        content.contains("[Image #1](/tmp/i/returned/q1/1-shot.png)"),
        "{content}"
    );
}
