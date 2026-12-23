//! A picture that could not be read goes again by itself, and only the owning machine's own word
//! makes it "moved or deleted" (`transcript/picture_reads.rs`, `transcript/images.rs`).

use ghostex_gx_chat_core::{ChatContext, ChatCore, ChatRpcMethod, Effect, Event, RpcOutcome};
use serde_json::{json, Value};

const PATH: &str = "/home/someone/shot.png";
const START: f64 = 1_793_622_600_000.0;

struct Chat {
    core: ChatCore,
    now: f64,
}

impl Chat {
    fn new() -> Self {
        let mut core = ChatCore::new();
        core.state_mut().core.controller_started = true;
        Self { core, now: START }
    }

    fn handle(&mut self, event: Event) -> Vec<Effect> {
        self.core.handle(
            event,
            ChatContext {
                now_ms: self.now,
                ..Default::default()
            },
        )
    }

    fn ask(&mut self) -> u64 {
        let action = serde_json::from_value(json!({ "type": "loadImage", "path": PATH })).unwrap();
        let effects = self.handle(Event::Action(Box::new(action)));
        read_in(&effects).expect("a read goes out")
    }

    /// Answers a read and returns what the renderer is told, if anything.
    fn answer(&mut self, request_id: u64, outcome: RpcOutcome) -> Option<Value> {
        let effects = self.handle(Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        });
        effects.into_iter().find_map(|effect| match effect {
            Effect::HostAction { action, params } if action == "chatImage" => Some(*params),
            _ => None,
        })
    }

    /// Lets `ms` pass and returns the read that goes out then.
    fn wait(&mut self, ms: f64) -> Option<u64> {
        self.now += ms;
        let effects = self.handle(Event::Tick);
        read_in(&effects)
    }
}

fn read_in(effects: &[Effect]) -> Option<u64> {
    effects.iter().find_map(|effect| match effect {
        Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::ReadSessionChatImage,
            params,
        } => {
            assert_eq!(params["path"], PATH);
            Some(*request_id)
        }
        _ => None,
    })
}

fn refused(code: Option<&str>, message: &str) -> RpcOutcome {
    RpcOutcome::Err {
        code: code.map(str::to_string),
        message: message.to_string(),
        endpoint: None,
    }
}

fn gone() -> RpcOutcome {
    refused(
        Some("notFound"),
        "The image file does not exist on this machine.",
    )
}

fn picture() -> RpcOutcome {
    RpcOutcome::Ok {
        result: json!({ "base64Data": "iVBORw0KGgo=", "mediaType": "image/png" }),
    }
}

#[test]
fn a_picture_that_arrives_a_moment_later_appears_by_itself() {
    let mut chat = Chat::new();
    let first = chat.ask();
    assert_eq!(chat.answer(first, gone()).unwrap()["reason"], "missing");
    assert_eq!(chat.wait(500.0), None, "not before the wait is over");
    let again = chat.wait(600.0).expect("read again after a second");
    // Still not there: nothing new to say, and one more try after a longer wait.
    assert_eq!(chat.answer(again, gone()), None);
    assert_eq!(chat.wait(1_100.0), None);
    let third = chat.wait(2_000.0).expect("read again after three seconds");
    let told = chat.answer(third, picture()).expect("the picture");
    assert_eq!(told["image"]["mediaType"], "image/png");
    assert_eq!(
        chat.wait(600_000.0),
        None,
        "a picture that is in is not read again"
    );
}

#[test]
fn a_deleted_picture_stops_being_read_and_try_again_starts_over() {
    let mut chat = Chat::new();
    let mut read = Some(chat.ask());
    let mut reads = 0;
    while let Some(request_id) = read {
        reads += 1;
        chat.answer(request_id, gone());
        read = chat.wait(61_000.0);
    }
    assert_eq!(reads, 6, "the first read and five more");
    let again = chat.ask();
    assert_eq!(
        chat.answer(again, gone()).unwrap()["reason"],
        "missing",
        "whoever asks is answered, also when nothing changed"
    );
    assert!(chat.wait(1_100.0).is_some());
}

#[test]
fn a_computer_that_does_not_answer_is_tried_until_it_does() {
    let mut chat = Chat::new();
    let mut read = chat.ask();
    for turn in 0..20 {
        let told = chat.answer(
            read,
            refused(None, "connection reset by peer (os error 104)"),
        );
        if turn == 0 {
            let told = told.expect("the first failure is told");
            assert_eq!(told["reason"], "unreachable");
            assert_eq!(
                told["error"],
                "Ghostex couldn't reach the computer it's on."
            );
        } else {
            assert_eq!(told, None);
        }
        read = chat.wait(61_000.0).expect("read again");
    }
    // The computer is back and says the file is gone: that is news.
    assert_eq!(chat.answer(read, gone()).unwrap()["reason"], "missing");
}

#[test]
fn only_a_file_the_machine_did_not_find_is_missing() {
    for (code, message, reason) in [
        (
            "invalidParams",
            "readSessionChatImage requires an absolute path.",
            "unreadable",
        ),
        (
            "notFound",
            "The image address did not answer on this machine.",
            "unreachable",
        ),
        (
            "internalError",
            "Could not read the image file.",
            "unreadable",
        ),
        ("notFound", "Not found.", "unreadable"),
    ] {
        let mut chat = Chat::new();
        let read = chat.ask();
        let told = chat.answer(read, refused(Some(code), message)).unwrap();
        assert_eq!(told["reason"], reason, "{message}");
        let words = told["error"].as_str().unwrap();
        assert!(!words.contains("readSessionChatImage"), "{words}");
    }
}

#[test]
fn a_file_that_is_no_picture_is_not_read_again() {
    let mut chat = Chat::new();
    let read = chat.ask();
    let answer = refused(Some("invalidParams"), "The file is not a recognized image.");
    assert_eq!(chat.answer(read, answer).unwrap()["reason"], "notImage");
    assert_eq!(chat.wait(120_000.0), None);
}

#[test]
fn a_hidden_chat_waits_until_it_is_shown() {
    let mut chat = Chat::new();
    let read = chat.ask();
    chat.answer(read, gone());
    chat.handle(Event::Visibility { shown: false });
    assert_eq!(chat.wait(5_000.0), None);
    let effects = chat.handle(Event::Visibility { shown: true });
    assert!(
        read_in(&effects).is_some(),
        "showing the chat reads what is due"
    );
}
