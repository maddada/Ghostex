//! A chat in a shared Codex must never get another chat's answer or question, and a chat that is
//! gone must stop working before anyone opens its conversation again: either fault loses or
//! doubles work, and nobody can see it from outside.

use std::io::Write;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::router::Router;

#[derive(Clone, Default)]
struct ToCodex(Arc<Mutex<Vec<u8>>>);

impl Write for ToCodex {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl ToCodex {
    /// The next message with this method, within two seconds.
    fn wait_for(&self, method: &str) -> Value {
        for _ in 0..200 {
            if let Some(found) = self.all().into_iter().find(|it| it["method"] == method) {
                return found;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("Codex was not told {method}: {:?}", self.all());
    }

    fn all(&self) -> Vec<Value> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn clear(&self) {
        self.0.lock().unwrap().clear();
    }
}

struct Chat {
    host: u64,
    lines: mpsc::Receiver<String>,
}

impl Chat {
    fn heard(&self) -> Vec<Value> {
        self.lines
            .try_iter()
            .map(|line| serde_json::from_str(&line).unwrap())
            .collect()
    }
}

fn router() -> (Arc<Router>, ToCodex) {
    let codex = ToCodex::default();
    let router = Router::new(Box::new(codex.clone()), json!({ "userAgent": "test" }));
    (Arc::new(router), codex)
}

/// A chat whose conversation `thread` is open.
fn chat(router: &Router, codex: &ToCodex, thread: &str) -> Chat {
    let (sender, lines) = mpsc::channel();
    let host = router.join(sender);
    let chat = Chat { host, lines };
    router.from_host(
        host,
        &json!({ "id": 1, "method": "thread/start", "params": {} }).to_string(),
    );
    let id = codex.wait_for("thread/start")["id"].clone();
    codex.clear();
    router.from_codex(&json!({ "id": id, "result": { "thread": { "id": thread } } }).to_string());
    assert_eq!(chat.heard()[0]["id"], 1);
    chat
}

fn says(router: &Router, message: Value) -> bool {
    router.from_codex(&message.to_string())
}

/// Codex's answer to whose conversation `child` is.
fn belongs_to(router: &Router, codex: &ToCodex, child: &str, parent: &str) -> bool {
    let question = codex.wait_for("thread/read");
    assert_eq!(question["params"]["threadId"], child);
    let about = json!({ "id": child, "parentThreadId": parent, "status": { "type": "active" } });
    says(
        router,
        json!({ "id": question["id"], "result": { "thread": about } }),
    )
}

fn turn(router: &Router, what: &str, thread: &str) -> bool {
    says(
        router,
        json!({ "method": format!("turn/{what}"),
            "params": { "threadId": thread, "turn": { "id": format!("turn of {thread}") } } }),
    )
}

#[test]
fn each_chat_hears_only_its_own_conversation() {
    let (router, codex) = router();
    let a = chat(&router, &codex, "thread-a");
    let b = chat(&router, &codex, "thread-b");

    // Both hosts number their requests alike; each gets its own answer.
    for (chat, thread) in [(&a, "thread-a"), (&b, "thread-b")] {
        let request = json!({ "id": 2, "method": "turn/start", "params": { "threadId": thread } });
        router.from_host(chat.host, &request.to_string());
    }
    let turns = codex.all();
    assert_ne!(turns[0]["id"], turns[1]["id"]);
    for turn in turns.iter().rev() {
        let of = turn["params"]["threadId"].as_str().unwrap();
        says(
            &router,
            json!({ "id": turn["id"], "result": { "turn": { "id": format!("turn of {of}") } } }),
        );
    }
    assert_eq!(a.heard()[0]["result"]["turn"]["id"], "turn of thread-a");
    assert_eq!(b.heard()[0]["result"]["turn"]["id"], "turn of thread-b");

    // Codex never says that it started a subagent, so the router asks whose it is. Its approval
    // goes to that chat, and only that chat can answer.
    codex.clear();
    says(
        &router,
        json!({ "id": 7, "method": "item/commandExecution/requestApproval",
            "params": { "threadId": "child-of-a", "command": "rm" } }),
    );
    assert!(a.heard().is_empty());
    belongs_to(&router, &codex, "child-of-a", "thread-a");
    assert_eq!(a.heard().last().unwrap()["id"], 7);
    assert!(b.heard().is_empty());
    codex.clear();
    let accept = json!({ "id": 7, "result": { "decision": "accept" } }).to_string();
    router.from_host(b.host, &accept);
    assert!(codex.all().is_empty());
    router.from_host(a.host, &accept);
    assert_eq!(codex.all()[0]["result"]["decision"], "accept");

    // What Codex says about the account is for everyone.
    says(
        &router,
        json!({ "method": "account/rateLimits/updated", "params": { "rateLimits": {} } }),
    );
    assert_eq!((a.heard().len(), b.heard().len()), (1, 1));
}

#[test]
fn a_chat_that_is_gone_stops_working_before_its_conversation_opens_again() {
    let (router, codex) = router();
    let a = chat(&router, &codex, "thread-a");
    let b = chat(&router, &codex, "thread-b");
    turn(&router, "started", "thread-a");
    turn(&router, "started", "thread-b");
    b.heard();
    codex.clear();

    // The host is killed in the middle of its turn, and the chat comes back at once.
    let leaving = {
        let router = router.clone();
        std::thread::spawn(move || router.leave(a.host))
    };
    let stop = codex.wait_for("turn/interrupt");
    assert_eq!(
        stop["params"],
        json!({ "threadId": "thread-a", "turnId": "turn of thread-a" })
    );
    let (sender, lines) = mpsc::channel();
    let again = Chat {
        host: router.join(sender),
        lines,
    };
    let coming_back = {
        let (router, host) = (router.clone(), again.host);
        std::thread::spawn(move || {
            let resume =
                json!({ "id": 1, "method": "thread/resume", "params": { "threadId": "thread-a" } });
            router.from_host(host, &resume.to_string());
        })
    };
    std::thread::sleep(Duration::from_millis(100));
    let told = |method: &str| codex.all().iter().any(|it| it["method"] == method);
    assert!(!told("thread/unsubscribe") && !told("thread/resume"));

    turn(&router, "completed", "thread-a");
    codex.wait_for("thread/unsubscribe");
    std::thread::sleep(Duration::from_millis(100));
    assert!(!told("thread/resume"));
    says(
        &router,
        json!({ "method": "thread/closed", "params": { "threadId": "thread-a" } }),
    );
    codex.wait_for("thread/resume");
    leaving.join().unwrap();
    coming_back.join().unwrap();

    // The other chat was never touched.
    assert!(codex
        .all()
        .iter()
        .all(|it| it["params"]["threadId"] != "thread-b"));
    assert!(b.heard().is_empty());
}

#[test]
fn a_subagent_stops_with_its_chat() {
    let (router, codex) = router();
    let a = chat(&router, &codex, "thread-a");
    turn(&router, "started", "child-of-a");
    belongs_to(&router, &codex, "child-of-a", "thread-a");
    codex.clear();

    let host = a.host;
    let leaving = {
        let router = router.clone();
        std::thread::spawn(move || router.leave(host))
    };
    let stop = codex.wait_for("turn/interrupt");
    assert_eq!(stop["params"]["threadId"], "child-of-a");
    turn(&router, "completed", "child-of-a");
    codex.wait_for("thread/unsubscribe");
    for thread in ["thread-a", "child-of-a"] {
        says(
            &router,
            json!({ "method": "thread/closed", "params": { "threadId": thread } }),
        );
    }
    leaving.join().unwrap();
    codex.clear();

    // One that shows up only after its chat is gone is nobody's, and is stopped as well.
    assert!(!turn(&router, "started", "late-child"));
    assert!(belongs_to(&router, &codex, "late-child", "thread-a"));
}
