//! A chat in a shared Codex must never get another chat's answer or question, and a chat that is
//! gone must stop working before anyone opens its conversation again: either fault loses or
//! doubles work, and nobody can see it from outside.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::outbox::{outbox, OutboxOut};
use super::router::{Router, ASK_AGAIN, UNKNOWN_LIMIT};
use super::EndReason;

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
    lines: OutboxOut,
}

impl Chat {
    fn heard(&self) -> Vec<Value> {
        self.lines
            .all()
            .iter()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

fn router() -> (Arc<Router>, ToCodex) {
    let codex = ToCodex::default();
    let router = Router::new(Box::new(codex.clone()), json!({ "userAgent": "test" }));
    (Arc::new(router), codex)
}

fn joined(router: &Router) -> Chat {
    let (sender, lines) = outbox();
    let host = router.join(sender);
    Chat { host, lines }
}

/// A chat whose conversation `thread` is open.
fn chat(router: &Router, codex: &ToCodex, thread: &str) -> Chat {
    let chat = joined(router);
    router.from_host(
        chat.host,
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
    codex.clear();
    assert_eq!(question["params"]["threadId"], child);
    let about = json!({ "id": child, "parentThreadId": parent, "status": { "type": "active" } });
    says(
        router,
        json!({ "id": question["id"], "result": { "thread": about } }),
    )
}

fn asks_to_run(router: &Router, id: u64, thread: &str) {
    says(
        router,
        json!({ "id": id, "method": "item/commandExecution/requestApproval",
            "params": { "threadId": thread, "command": "rm" } }),
    );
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
    asks_to_run(&router, 7, "child-of-a");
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

    // What Codex says about the account is for everyone, but its usage only for the chat it is
    // working on.
    for (method, heard) in [
        ("account/updated", (1, 1)),
        ("account/rateLimits/updated", (1, 0)),
    ] {
        says(&router, json!({ "method": method, "params": {} }));
        assert_eq!((a.heard().len(), b.heard().len()), heard);
    }
}

#[test]
fn a_chat_cant_reach_into_the_conversation_of_another() {
    let (router, codex) = router();
    let a = chat(&router, &codex, "thread-a");
    let b = chat(&router, &codex, "thread-b");
    for method in [
        "turn/start",
        "turn/steer",
        "turn/interrupt",
        "thread/revert",
    ] {
        let request =
            json!({ "id": 2, "method": method, "params": { "threadId": "thread-a" } }).to_string();
        router.from_host(b.host, &request);
        assert!(codex.all().is_empty(), "{method}");
        assert!(b.heard()[0]["error"].is_object(), "{method}");
        router.from_host(a.host, &request);
        codex.wait_for(method);
        codex.clear();
    }
}

/// Codex waits for the answer to every question, so one nobody hears holds a subagent up for good.
#[test]
fn a_subagents_question_always_gets_an_answer() {
    let (router, codex) = router();
    let a = chat(&router, &codex, "thread-a");

    // A subagent of a subagent, and Codex can't say at once whose that one is.
    asks_to_run(&router, 7, "grandchild-of-a");
    assert!(!belongs_to(
        &router,
        &codex,
        "grandchild-of-a",
        "child-of-a"
    ));
    let question = codex.wait_for("thread/read");
    codex.clear();
    assert_eq!(question["params"]["threadId"], "child-of-a");
    says(
        &router,
        json!({ "id": question["id"], "error": { "code": -32600, "message": "not now" } }),
    );
    assert!(codex.all().is_empty() && a.heard().is_empty());
    assert!(!router.tick(Instant::now() + ASK_AGAIN));
    belongs_to(&router, &codex, "child-of-a", "thread-a");
    assert_eq!(a.heard()[0]["id"], 7);

    // One Codex never says anything about is refused in the end.
    asks_to_run(&router, 8, "nobody-knows");
    codex.wait_for("thread/read");
    codex.clear();
    router.tick(Instant::now() + UNKNOWN_LIMIT);
    let refusal = &codex.all()[0];
    assert!(refusal["id"] == 8 && refusal["error"].is_object());
}

#[test]
fn a_conversation_that_opens_after_its_chat_left_is_let_go() {
    let (router, codex) = router();
    let chat = joined(&router);
    let request = json!({ "id": 1, "method": "thread/start", "params": {} });
    router.from_host(chat.host, &request.to_string());
    let id = codex.wait_for("thread/start")["id"].clone();
    let leaving = {
        let router = router.clone();
        std::thread::spawn(move || router.leave(chat.host))
    };
    std::thread::sleep(Duration::from_millis(100));
    assert!(!leaving.is_finished());
    says(
        &router,
        json!({ "id": id, "result": { "thread": { "id": "late" } } }),
    );
    let let_go = codex.wait_for("thread/unsubscribe");
    assert_eq!(let_go["params"]["threadId"], "late");
    says(
        &router,
        json!({ "method": "thread/closed", "params": { "threadId": "late" } }),
    );
    leaving.join().unwrap();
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
    let again = joined(&router);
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

/// Ending a Codex that works loses every chat's reply, and one that is frozen holds up every chat.
#[test]
fn only_a_codex_that_answers_nothing_is_taken_for_frozen() {
    let step = Duration::from_millis(500);
    // Looks for `seconds`, and says when Codex was asked.
    let look = |router: &Router, seconds: u64| {
        for _ in 0..seconds * 2 {
            if router.look_whether_alive(step) {
                router.ask_if_there();
            }
        }
    };
    let talks = json!({ "method": "item/started", "params": { "threadId": "a" } }).to_string();

    let (silent, codex) = router();
    let _chat = chat(&silent, &codex, "a");
    look(&silent, 65);
    assert_eq!(silent.must_end(), None);
    look(&silent, 10);
    assert_eq!(silent.must_end(), Some(EndReason::Frozen));

    let (answering, codex) = router();
    for _ in 0..30 {
        look(&answering, 50);
        let id = codex.wait_for("thread/loaded/list")["id"].clone();
        codex.clear();
        answering.from_codex(&json!({ "id": id, "result": { "data": [] } }).to_string());
    }
    assert_eq!(answering.must_end(), None);

    let (talking, codex) = router();
    let _chat = chat(&talking, &codex, "a");
    for _ in 0..10 {
        look(&talking, 10);
        talking.from_codex(&talks);
    }
    assert_eq!(talking.must_end(), None);
    for _ in 0..4 {
        look(&talking, 10);
        talking.from_codex(&talks);
    }
    assert_eq!(talking.must_end(), Some(EndReason::Frozen));

    // Busy, and late with everything, but a chat's request still got its answer.
    let (late, codex) = router();
    let waits = chat(&late, &codex, "a");
    look(&late, 50);
    late.from_host(
        waits.host,
        &json!({ "id": 2, "method": "turn/start", "params": { "threadId": "a" } }).to_string(),
    );
    let id = codex.wait_for("turn/start")["id"].clone();
    late.from_codex(&json!({ "id": id, "result": {} }).to_string());
    look(&late, 50);
    assert_eq!(late.must_end(), None);

    let (slept, _codex) = router();
    look(&slept, 20);
    slept.look_whether_alive(Duration::from_secs(8 * 60 * 60));
    assert_eq!(slept.must_end(), None);
}
