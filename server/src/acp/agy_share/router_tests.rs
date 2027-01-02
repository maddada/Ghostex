//! A chat in a shared `agy` must never get another chat's answer, question or variables, and a chat
//! that is gone must stop working before anyone opens its conversation again: either fault loses or
//! doubles work, and nobody can see it from outside.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::router::AgyRouter;
use super::shells::Shells;
use crate::acp::codex_share::outbox::{outbox, OutboxOut};
use crate::acp::codex_share::serve::ChatRouter;

#[derive(Clone, Default)]
struct ToAgy(Arc<Mutex<Vec<u8>>>, Arc<AtomicBool>);

impl Write for ToAgy {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.1.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// A router whose agy is this test, and what it did outside of it.
struct Shared {
    router: Arc<AgyRouter>,
    agy: ToAgy,
    /// The marks whose tool servers were ended.
    ended: Arc<Mutex<Vec<String>>>,
    dir: PathBuf,
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

struct Chat {
    host: u64,
    lines: OutboxOut,
}

impl Chat {
    /// Without the word that agy has a message, which has a test of its own.
    fn heard(&self) -> Vec<Value> {
        let mut heard = self.all_heard();
        heard.retain(|it| it["method"] != super::TAKEN);
        heard
    }

    fn all_heard(&self) -> Vec<Value> {
        let lines = self.lines.all();
        lines
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Shared {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ghostex-agy-{name}-{}", std::process::id()));
        let path = std::env::var("PATH").unwrap();
        let shells = Shells::prepare_in(dir.join("bin"), dir.join("chats"), &path).unwrap();
        let (agy, ended) = (ToAgy::default(), Arc::new(Mutex::new(Vec::new())));
        let marks = ended.clone();
        let begun = json!({ "protocolVersion": 1 });
        let router = AgyRouter::new(Box::new(agy.clone()), begun, shells, move |mark| {
            marks.lock().unwrap().push(mark.to_string());
        });
        let router = Arc::new(router);
        Self {
            router,
            agy,
            ended,
            dir,
        }
    }

    fn asked_of_agy(&self) -> Vec<Value> {
        let bytes = self.agy.0.lock().unwrap().clone();
        let text = String::from_utf8(bytes).unwrap();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The next message with this method, within two seconds.
    fn wait_for(&self, method: &str) -> Value {
        for _ in 0..200 {
            if let Some(found) = self
                .asked_of_agy()
                .into_iter()
                .find(|it| it["method"] == method)
            {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("agy was not told {method}: {:?}", self.asked_of_agy());
    }

    fn clear(&self) {
        self.agy.0.lock().unwrap().clear();
    }

    fn agy_says(&self, message: Value) {
        self.router.from_agent(&message.to_string());
    }

    fn sends(&self, chat: &Chat, message: Value) {
        self.router.from_host(chat.host, &message.to_string());
    }

    /// A chat that said who it is; its token is `name`.
    fn joined(&self, name: &str) -> Chat {
        let (sender, lines) = outbox();
        let host = self.router.join(sender);
        let chat = Chat { host, lines };
        let variables = json!({
            "GHOSTEX_SESSION_TOKEN": name,
            "GHOSTEX_GLOBAL_SESSION_REF": format!("S1:P1:{name}"),
        });
        self.sends(
            &chat,
            json!({ "method": "ghostex/chat", "params": variables }),
        );
        chat
    }

    /// A chat whose conversation `id` is open.
    fn chat(&self, id: &str) -> Chat {
        let chat = self.joined(id);
        self.sends(
            &chat,
            json!({ "id": 1, "method": "session/new", "params": { "cwd": "/" } }),
        );
        let asked = self.wait_for("session/new")["id"].clone();
        self.clear();
        self.agy_says(json!({ "id": asked, "result": { "sessionId": id } }));
        assert_eq!(chat.heard()[0]["id"], 1);
        chat
    }

    /// The variables the commands of `conversation` get; `None` without any.
    fn variables_of(&self, conversation: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.join("chats").join(conversation)).ok()
    }

    /// What happens when a chat's host is gone; it goes on by itself.
    fn leaves(&self, chat: &Chat) -> std::thread::JoinHandle<()> {
        let (router, host) = (self.router.clone(), chat.host);
        std::thread::spawn(move || router.leave(host))
    }
}

fn prompt(id: u64, conversation: &str) -> Value {
    json!({ "id": id, "method": "session/prompt", "params": { "sessionId": conversation } })
}

fn asks_to_run(id: u64, conversation: &str) -> Value {
    json!({
        "id": id,
        "method": "session/request_permission",
        "params": { "sessionId": conversation, "toolCall": { "title": "rm" } },
    })
}

#[test]
fn each_chat_hears_only_its_own_conversation() {
    let shared = Shared::new("hears");
    let (a, b) = (shared.chat("chat-a"), shared.chat("chat-b"));

    // Both hosts number their requests alike; each gets its own answer.
    shared.sends(&a, prompt(2, "chat-a"));
    shared.sends(&b, prompt(2, "chat-b"));
    let turns = shared.asked_of_agy();
    assert_ne!(turns[0]["id"], turns[1]["id"]);
    for turn in turns.iter().rev() {
        let of = turn["params"]["sessionId"].clone();
        shared.agy_says(json!({ "id": turn["id"], "result": { "of": of } }));
    }
    for (chat, of) in [(&a, "chat-a"), (&b, "chat-b")] {
        let heard = chat.heard();
        assert_eq!(heard.len(), 1);
        assert_eq!(
            (&heard[0]["id"], &heard[0]["result"]["of"]),
            (&json!(2), &json!(of))
        );
    }

    shared.agy_says(
        json!({ "method": "session/update", "params": { "sessionId": "chat-b", "update": {} } }),
    );
    // Nobody's, so nobody hears it.
    shared.agy_says(json!({ "method": "session/update", "params": { "sessionId": "chat-c" } }));
    shared.agy_says(json!({ "method": "news", "params": {} }));
    assert!(a.heard().is_empty());
    assert_eq!(b.heard().len(), 1);
}

/// The host calls a message delivered when it hears this (host/transport.rs, `start_prompt`).
#[test]
fn a_message_counts_as_taken_only_when_agy_got_it() {
    let shared = Shared::new("taken");
    let a = shared.chat("chat-a");
    shared.sends(&a, prompt(2, "chat-a"));
    assert_eq!(a.all_heard(), [super::taken(&json!(2))]);
    // agy died, and nobody has noticed yet.
    shared.agy.1.store(true, Ordering::Release);
    shared.sends(&a, prompt(3, "chat-a"));
    assert!(a.all_heard().is_empty());
}

#[test]
fn a_question_is_answered_by_the_chat_that_was_asked() {
    let shared = Shared::new("asks");
    let (a, b) = (shared.chat("chat-a"), shared.chat("chat-b"));
    shared.agy_says(asks_to_run(7, "chat-a"));
    assert_eq!(a.heard()[0]["id"], 7);
    assert!(b.heard().is_empty());

    let yes =
        json!({ "id": 7, "result": { "outcome": { "outcome": "selected", "optionId": "allow" } } });
    shared.sends(&b, yes.clone());
    assert!(shared.asked_of_agy().is_empty(), "b answered for a");
    shared.sends(&a, yes.clone());
    shared.sends(&a, yes.clone());
    assert_eq!(shared.asked_of_agy(), [yes], "a answers once");
}

#[test]
fn a_chat_can_do_nothing_in_another_ones_conversation() {
    let shared = Shared::new("apart");
    let (a, b) = (shared.chat("chat-a"), shared.chat("chat-b"));
    for (id, method) in [
        (3, "session/prompt"),
        (4, "session/close"),
        (5, "session/set_mode"),
    ] {
        let request = json!({ "id": id, "method": method, "params": { "sessionId": "chat-a" } });
        shared.sends(&b, request);
        assert!(!b.heard()[0]["error"].is_null(), "{method}");
    }
    shared.sends(
        &b,
        json!({ "method": "session/cancel", "params": { "sessionId": "chat-a" } }),
    );
    // For all chats at once: signing out, or every conversation there is.
    for (id, method) in [(6, "logout"), (7, "session/list")] {
        shared.sends(&b, json!({ "id": id, "method": method, "params": {} }));
        assert!(!b.heard()[0]["error"].is_null(), "{method}");
    }
    assert!(shared.asked_of_agy().is_empty());

    // Nor can it open it while `a` has it: both would get every message.
    let router = shared.router.clone();
    let host = b.host;
    let opening = std::thread::spawn(move || {
        let request = json!({ "id": 8, "method": "session/resume",
            "params": { "sessionId": "chat-a", "cwd": "/" } });
        router.from_host(host, &request.to_string());
    });
    opening.join().unwrap();
    assert!(!b.heard()[0]["error"].is_null());
    assert!(shared.asked_of_agy().is_empty());
    assert!(a.heard().is_empty());
}

#[test]
fn the_commands_of_a_conversation_get_its_own_chats_variables() {
    let shared = Shared::new("variables");
    let a = shared.joined("token-of-a");
    shared.sends(
        &a,
        json!({ "id": 1, "method": "session/new", "params": { "cwd": "/",
            "mcpServers": [{ "name": "ghostex", "command": "/g", "args": ["tools"], "env": [] }] } }),
    );
    let asked = shared.wait_for("session/new");
    shared.clear();
    // What agy says before it names the new conversation waits for its chat.
    let early =
        json!({ "method": "session/update", "params": { "sessionId": "new", "update": {} } });
    shared.agy_says(early);
    assert!(a.heard().is_empty() && shared.variables_of("new").is_none());
    shared.agy_says(json!({ "id": asked["id"], "result": { "sessionId": "new" } }));
    assert!(shared.variables_of("new").unwrap().contains("token-of-a"));
    let heard = a.heard();
    assert_eq!(heard.len(), 2, "{heard:?}");

    // Two chats' tool servers have two names, and the chat knows its own by the usual one.
    let server = &asked["params"]["mcpServers"][0];
    let name = server["name"].as_str().unwrap();
    assert!(name.starts_with("ghostex-") && name.len() > "ghostex-".len());
    let args = server["args"].as_array().unwrap();
    assert_eq!(args[2..], [json!("/"), json!("/g"), json!("tools")]);
    let call = json!({ "toolCallId": "1", "rawInput": { "ServerName": name, "ToolName": "show" } });
    shared.agy_says(
        json!({ "method": "session/update", "params": { "sessionId": "new", "update": call } }),
    );
    let said = &a.heard()[0]["params"]["update"]["rawInput"];
    assert_eq!(said["ServerName"], "ghostex");

    // A conversation that is opened again gets the variables of the chat that opens it.
    let b = shared.joined("token-of-b");
    shared.sends(
        &b,
        json!({ "id": 1, "method": "session/resume", "params": { "sessionId": "old", "cwd": "/" } }),
    );
    let opening = shared.wait_for("session/resume");
    assert!(shared.variables_of("old").unwrap().contains("token-of-b"));
    shared.agy_says(json!({ "id": opening["id"], "error": { "code": -32603, "message": "no" } }));
    assert!(shared.variables_of("old").is_none());
}

/// A host that was killed in the middle of a turn: its conversation stops, its questions are
/// answered, its tool servers end, and only then the chat can come back to it.
#[test]
fn a_chat_that_is_gone_stops_before_it_can_come_back() {
    let shared = Shared::new("gone");
    let (a, b) = (shared.chat("chat-a"), shared.chat("chat-b"));
    shared.sends(&a, prompt(2, "chat-a"));
    shared.sends(&b, prompt(2, "chat-b"));
    let turns = shared.asked_of_agy();
    shared.agy_says(asks_to_run(9, "chat-a"));
    shared.clear();

    let leaving = shared.leaves(&a);
    let close = shared.wait_for("session/close");
    assert_eq!(close["params"]["sessionId"], "chat-a");
    let refused = &shared.asked_of_agy()[0];
    assert_eq!(
        (&refused["id"], &refused["result"]["outcome"]["outcome"]),
        (&json!(9), &json!("cancelled"))
    );

    // It comes back at once, and has to wait.
    let again = shared.joined("chat-a");
    let (router, host) = (shared.router.clone(), again.host);
    let resuming = std::thread::spawn(move || {
        let request = json!({ "id": 1, "method": "session/resume",
            "params": { "sessionId": "chat-a", "cwd": "/" } });
        router.from_host(host, &request.to_string());
    });
    std::thread::sleep(Duration::from_millis(100));
    let opened = |shared: &Shared| {
        let asked = shared.asked_of_agy();
        asked.iter().any(|it| it["method"] == "session/resume")
    };
    assert!(!opened(&shared) && shared.ended.lock().unwrap().is_empty());
    shared.agy_says(json!({ "id": turns[0]["id"], "result": { "stopReason": "cancelled" } }));
    assert!(!opened(&shared));
    shared.agy_says(json!({ "id": close["id"], "result": {} }));
    leaving.join().unwrap();
    resuming.join().unwrap();
    assert_eq!(shared.ended.lock().unwrap().len(), 1);
    assert!(opened(&shared));
    assert!(shared.variables_of("chat-a").is_some());

    // Nothing of that reached the other chat, whose reply goes on.
    assert!(b.heard().is_empty() && shared.router.must_end().is_none());
    shared.agy_says(json!({ "id": turns[1]["id"], "result": { "stopReason": "end_turn" } }));
    assert_eq!(b.heard()[0]["result"]["stopReason"], "end_turn");
}

/// Someone who signed in again must not get the agy that is still signed out.
#[test]
fn an_agy_that_is_signed_out_takes_no_more_chats() {
    let shared = Shared::new("signed-out");
    let a = shared.chat("chat-a");
    shared.sends(&a, prompt(2, "chat-a"));
    let turn = shared.asked_of_agy()[0]["id"].clone();
    assert!(!shared.router.takes_no_more());
    let error = json!({ "code": -32000, "message": "Authentication required" });
    shared.agy_says(json!({ "id": turn, "error": error }));
    assert!(shared.router.takes_no_more());
    assert_eq!(a.heard()[0]["id"], 2);
}

#[test]
fn a_failed_close_cannot_confirm_a_move() {
    let shared = Shared::new("close-error");
    let a = shared.chat("chat-a");
    shared.agy_says(json!({"method": super::router::CLOSED, "params": {"sessionId": "chat-a"}}));
    assert!(a.heard().is_empty());
    let leaving = shared.leaves(&a);
    let close = shared.wait_for("session/close");
    shared.agy_says(json!({"id": close["id"], "error": {"code": -32603, "message": "no"}}));
    assert!(shared.router.must_end().is_some());
    shared.router.agent_ended();
    leaving.join().unwrap();
    assert!(a.heard().is_empty());
}

#[test]
fn a_move_has_a_deadline_even_during_another_reply() {
    let shared = Shared::new("move-timeout");
    let (a, b) = (shared.chat("chat-a"), shared.chat("chat-b"));
    shared.sends(&b, prompt(2, "chat-b"));
    shared
        .router
        .look_at_leaving(a.host, Duration::from_secs(60));
    assert!(shared.router.must_end().is_none());
    shared.sends(&a, json!({"method": super::LEAVE}));
    shared
        .router
        .look_at_leaving(a.host, Duration::from_secs(60));
    assert!(shared.router.must_end().is_some());
}
