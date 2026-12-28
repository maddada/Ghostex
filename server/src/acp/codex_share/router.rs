//! Whose message is whose inside the shared Codex, and what happens to a chat whose host is gone.
//!
//! Every host numbers its own requests and every message about a chat names its conversation
//! (`threadId`), so a host sees only its own answers, its own conversation and the conversations of
//! its subagents, and what concerns the whole account.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::sync::mpsc::Sender;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub(super) type HostId = u64;

/// Holds the subagents whose chat is already gone until they are stopped.
pub(super) const NOBODY: HostId = 0;

/// How long a host waits for a conversation another chat still has open before it hears that.
const TAKEN_WAIT: Duration = Duration::from_secs(5);
/// How long the end of a chat's running turn is asked for.
const INTERRUPT_LIMIT: Duration = Duration::from_secs(60);
const INTERRUPT_AGAIN: Duration = Duration::from_secs(5);
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// How long a message of a conversation nobody has yet is kept: the answer that says whose it is
/// is on its way.
const EARLY_LIMIT: Duration = Duration::from_secs(30);
const EARLY_LINES: usize = 512;

pub(super) struct Router {
    state: Mutex<State>,
    changed: Condvar,
    codex: Mutex<Option<Box<dyn Write + Send>>>,
    /// What Codex answered to `initialize`; every host asks the same.
    initialized: Value,
}

#[derive(Default)]
struct State {
    next_call: u64,
    next_host: HostId,
    hosts: HashMap<HostId, Sender<String>>,
    leaving: HashSet<HostId>,
    calls: HashMap<u64, Call>,
    threads: HashMap<String, Thread>,
    /// Codex's open questions (approvals and the like) by id, and who was asked.
    asked: HashMap<String, HostId>,
    early: Vec<Early>,
    codex_ended: bool,
}

/// A request on its way to Codex.
struct Call {
    /// `None` for the router's own.
    host: Option<HostId>,
    id: Value,
    kind: CallKind,
}

enum CallKind {
    /// Opens a conversation; the id is known for a resume.
    Opens(Option<String>),
    StartsTurn(String),
    /// The router's own question whose conversation this is.
    WhoseIs(String),
    LetsGo(String),
    Other,
}

/// A conversation that is loaded in Codex.
struct Thread {
    host: HostId,
    /// The turn that runs in it.
    turn: Option<String>,
    /// The turn that ended last: the answer to `turn/start` may come after its end.
    ended_turn: Option<String>,
    /// A resume that Codex has not answered yet.
    opening: bool,
}

impl Thread {
    fn of(host: HostId, opening: bool) -> Self {
        Self {
            host,
            turn: None,
            ended_turn: None,
            opening,
        }
    }
}

struct Early {
    thread: String,
    at: Instant,
    message: Value,
}

/// What Codex must be told after its message, once the state is free again.
#[derive(Default)]
struct FollowUp {
    /// Questions nobody can answer.
    refused: Vec<Value>,
    /// Conversations whose chat is asked for, with the number of that request.
    whose: Vec<(u64, String)>,
}

impl Router {
    pub(super) fn new(codex: Box<dyn Write + Send>, initialized: Value) -> Self {
        Self {
            state: Mutex::default(),
            changed: Condvar::new(),
            codex: Mutex::new(Some(codex)),
            initialized,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Never called while the state is held: Codex may only read again once we read from it.
    fn to_codex(&self, message: &Value) {
        let mut line = message.to_string();
        line.push('\n');
        if let Some(codex) = self
            .codex
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_mut()
        {
            let _ = codex
                .write_all(line.as_bytes())
                .and_then(|()| codex.flush());
        }
    }

    /// Codex ends by itself once its input is closed.
    pub(super) fn close_codex(&self) {
        *self.codex.lock().unwrap_or_else(|p| p.into_inner()) = None;
    }

    pub(super) fn join(&self, lines: Sender<String>) -> HostId {
        let mut state = self.state();
        state.next_host += 1;
        let host = state.next_host;
        // A Codex that ended meanwhile: the sender is dropped here, which ends the connection.
        if !state.codex_ended {
            state.hosts.insert(host, lines);
        }
        host
    }

    pub(super) fn from_host(&self, host: HostId, line: &str) {
        let Ok(mut message) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let method = message["method"].as_str().map(str::to_string);
        let id = message.get("id").cloned().filter(|id| !id.is_null());
        match (method.as_deref(), id) {
            (Some("initialize"), Some(id)) => {
                let answer = json!({ "id": id, "result": self.initialized });
                self.state().tell(host, &answer);
            }
            (Some("initialized"), None) => {}
            (Some(method), Some(id)) => {
                let thread = message["params"]["threadId"].as_str().map(str::to_string);
                let kind = match (method, thread) {
                    ("thread/start" | "thread/fork", _) => CallKind::Opens(None),
                    ("thread/resume", Some(thread)) => {
                        if let Err(refusal) = self.claim(host, &thread) {
                            let answer = json!({ "id": id, "error": refusal });
                            self.state().tell(host, &answer);
                            return;
                        }
                        CallKind::Opens(Some(thread))
                    }
                    ("turn/start", Some(thread)) => CallKind::StartsTurn(thread),
                    _ => CallKind::Other,
                };
                message["id"] = json!(self.state().call(Some(host), id, kind));
                self.to_codex(&message);
            }
            (Some(_), None) => self.to_codex(&message),
            // An answer to a question of Codex's, taken only from the chat that was asked.
            (None, Some(id)) => {
                let asked = {
                    let mut state = self.state();
                    let own = state.asked.get(&id.to_string()) == Some(&host);
                    own.then(|| state.asked.remove(&id.to_string()))
                };
                if asked.is_some() {
                    self.to_codex(&message);
                }
            }
            (None, None) => {}
        }
    }

    /// Makes `host` the chat of `thread` before Codex is asked to open it.
    ///
    /// A conversation another chat just left is waited for: Codex would let this one join it as
    /// it is loaded, with the other chat's variables and permissions. One another chat really has
    /// open is refused as Codex refuses it to a second program.
    fn claim(&self, host: HostId, thread: &str) -> Result<(), Value> {
        let since = Instant::now();
        let mut state = self.state();
        loop {
            let holder = state.threads.get(thread).map(|thread| thread.host);
            let limit = match holder {
                None => {
                    state
                        .threads
                        .insert(thread.to_string(), Thread::of(host, true));
                    return Ok(());
                }
                Some(holder) if holder == host => return Ok(()),
                Some(holder) if state.leaving.contains(&holder) => INTERRUPT_LIMIT,
                Some(_) => TAKEN_WAIT,
            };
            let Some(left) = limit.checked_sub(since.elapsed()) else {
                return Err(json!({
                    "code": -32600,
                    "message": format!("thread {thread} already has an active writer in another chat"),
                }));
            };
            state = self
                .changed
                .wait_timeout(state, left.min(Duration::from_secs(1)))
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    /// Says whether a subagent works for no chat any more: the caller then has `NOBODY` leave,
    /// which this thread can't, as it is the one that hears Codex's answers.
    pub(super) fn from_codex(&self, line: &str) -> bool {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        let (follow_up, stray) = {
            let mut state = self.state();
            let mut follow_up = FollowUp::default();
            if message.get("method").is_some() {
                state.sent_by_codex(message, &mut follow_up);
            } else {
                state.answered_by_codex(message, &mut follow_up);
            }
            let stray = !state.leaving.contains(&NOBODY) && !state.threads_of(NOBODY).is_empty();
            if stray {
                state.leaving.insert(NOBODY);
            }
            (follow_up, stray)
        };
        self.changed.notify_all();
        for id in follow_up.refused {
            self.refuse(&id, "No chat has this conversation open.");
        }
        for (id, thread) in follow_up.whose {
            self.to_codex(&json!({
                "id": id, "method": "thread/read", "params": { "threadId": thread },
            }));
        }
        stray
    }

    fn refuse(&self, id: &Value, why: &str) {
        self.to_codex(&json!({ "id": id, "error": { "code": -32000, "message": why } }));
    }

    /// `host` is gone, however it went.
    ///
    /// CDXC:AgentProviders 2026-12-28 WHY:
    /// With a Codex of its own a closed, slept or killed chat stopped working because its Codex went with it, and that end also freed the conversation for ChatGPT's Archive, a terminal or another computer (driver_codex/run.rs, session_native_release.rs `codex_writer_due`). A shared Codex goes on: measured with codex-cli 0.180.0, a turn ran to its end after its client was gone. So the running turn is interrupted first, the subagents' ones too, and then the conversations are let go. Codex is started with `thread_unload_delay_secs=0` (acp/spec.rs), so it closes them at once (2 to 8 ms) instead of half an hour later.
    pub(super) fn leave(&self, host: HostId) {
        self.state().leaving.insert(host);
        let until = Instant::now() + INTERRUPT_LIMIT;
        // A subagent can still show up while its chat's own turn is being stopped.
        loop {
            // An answer on its way can still open a conversation or name a turn.
            self.wait(ANSWER_LIMIT, |state| !state.awaits_news(host));
            let running = self.state().running_turns(host);
            let too_late = Instant::now() >= until;
            if !running.is_empty() && !too_late {
                for (thread, turn) in running {
                    self.own_call(
                        "turn/interrupt",
                        json!({ "threadId": thread, "turnId": turn }),
                        CallKind::Other,
                    );
                }
                self.wait(INTERRUPT_AGAIN, |state| {
                    state.running_turns(host).is_empty()
                });
                continue;
            }
            if !running.is_empty() {
                super::serve::log("a turn of a closed chat could not be stopped");
            }
            self.refuse_questions_to(host);
            let threads = self.state().threads_of(host);
            if threads.is_empty() {
                break;
            }
            for thread in threads {
                self.own_call(
                    "thread/unsubscribe",
                    json!({ "threadId": thread }),
                    CallKind::LetsGo(thread),
                );
            }
            self.wait(ANSWER_LIMIT, |state| {
                state.threads_of(host).is_empty() || !state.running_turns(host).is_empty()
            });
            if too_late {
                break;
            }
        }
        let mut state = self.state();
        state.threads.retain(|_, thread| thread.host != host);
        state.calls.retain(|_, call| call.host != Some(host));
        state.leaving.remove(&host);
        state.hosts.remove(&host);
        drop(state);
        self.changed.notify_all();
    }

    fn refuse_questions_to(&self, host: HostId) {
        let unanswered: Vec<String> = {
            let mut state = self.state();
            let of_host = |(id, asked): (&String, &HostId)| (*asked == host).then(|| id.clone());
            let ids: Vec<String> = state.asked.iter().filter_map(of_host).collect();
            ids.iter().for_each(|id| {
                state.asked.remove(id);
            });
            ids
        };
        for id in unanswered {
            if let Ok(id) = serde_json::from_str(&id) {
                self.refuse(&id, "The chat was closed.");
            }
        }
    }

    fn own_call(&self, method: &str, params: Value, kind: CallKind) {
        let id = self.state().call(None, Value::Null, kind);
        self.to_codex(&json!({ "id": id, "method": method, "params": params }));
    }

    /// Waits until `done`, Codex ended or the time is up.
    fn wait(&self, limit: Duration, done: impl Fn(&State) -> bool) {
        let state = self.state();
        let _ = self
            .changed
            .wait_timeout_while(state, limit, |state| !state.codex_ended && !done(state))
            .unwrap_or_else(|p| p.into_inner());
    }

    /// Ends every chat's connection, which is how they notice.
    pub(super) fn codex_ended(&self) {
        let mut state = self.state();
        state.codex_ended = true;
        state.hosts.clear();
        state.threads.clear();
        state.calls.clear();
        drop(state);
        self.changed.notify_all();
    }
}

impl State {
    fn call(&mut self, host: Option<HostId>, id: Value, kind: CallKind) -> u64 {
        self.next_call += 1;
        self.calls.insert(self.next_call, Call { host, id, kind });
        self.next_call
    }

    fn tell(&self, host: HostId, message: &Value) {
        if let Some(lines) = self.hosts.get(&host) {
            let _ = lines.send(message.to_string());
        }
    }

    fn threads_of(&self, host: HostId) -> Vec<String> {
        self.threads
            .iter()
            .filter(|(_, thread)| thread.host == host)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Whether an answer is on its way that can give `host` one more conversation or turn.
    fn awaits_news(&self, host: HostId) -> bool {
        self.calls.values().any(|call| match call.kind {
            CallKind::WhoseIs(_) => true,
            CallKind::Opens(_) | CallKind::StartsTurn(_) => call.host == Some(host),
            _ => false,
        })
    }

    fn running_turns(&self, host: HostId) -> Vec<(String, String)> {
        self.threads
            .iter()
            .filter(|(_, thread)| thread.host == host)
            .filter_map(|(id, thread)| Some((id.clone(), thread.turn.clone()?)))
            .collect()
    }

    fn answered_by_codex(&mut self, mut answer: Value, follow_up: &mut FollowUp) {
        let Some(call) = answer["id"].as_u64().and_then(|id| self.calls.remove(&id)) else {
            return;
        };
        let Some(host) = call.host else {
            match call.kind {
                CallKind::WhoseIs(thread) => self.adopt(thread, &answer, follow_up),
                // Not loaded any more, so no `thread/closed` will come.
                CallKind::LetsGo(thread) if answer["result"]["status"] != "unsubscribed" => {
                    self.threads.remove(&thread);
                }
                _ => {}
            }
            return;
        };
        let mut opened = None;
        match call.kind {
            CallKind::Opens(asked) => {
                opened = answer["result"]["thread"]["id"]
                    .as_str()
                    .map(str::to_string);
                if let Some(asked) = asked.filter(|asked| opened.as_ref() != Some(asked)) {
                    if self.threads.get(&asked).is_some_and(|it| it.opening) {
                        self.threads.remove(&asked);
                    }
                }
                if let Some(id) = opened.as_ref() {
                    self.threads
                        .entry(id.clone())
                        .or_insert_with(|| Thread::of(host, false))
                        .opening = false;
                }
            }
            CallKind::StartsTurn(thread) => {
                let turn = answer["result"]["turn"]["id"].as_str().map(str::to_string);
                if let (Some(thread), Some(turn)) = (self.threads.get_mut(&thread), turn) {
                    if thread.ended_turn.as_ref() != Some(&turn) {
                        thread.turn = Some(turn);
                    }
                }
            }
            CallKind::WhoseIs(_) | CallKind::LetsGo(_) | CallKind::Other => {}
        }
        answer["id"] = call.id;
        self.tell(host, &answer);
        if let Some(thread) = opened {
            self.deliver_early(&thread, follow_up);
        }
    }

    /// Gives a subagent to the chat of the conversation that started it.
    ///
    /// CDXC:AgentProviders 2026-12-28 WHY:
    /// Codex tells its client about a subagent's work without ever saying that it started one: measured with codex-cli 0.180.0, there is no `thread/started` for it, and the parent's tool call names it only after its first messages. Such a subagent asked its questions of nobody and worked on after its chat was closed. `thread/read` names the parent, so Codex is asked about every conversation nobody here knows.
    fn adopt(&mut self, thread: String, answer: &Value, follow_up: &mut FollowUp) {
        let about = &answer["result"]["thread"];
        let Some(parent) = about["parentThreadId"].as_str() else {
            return;
        };
        if about["status"]["type"] == "notLoaded" || self.threads.contains_key(&thread) {
            return;
        }
        let host = self.threads.get(parent).map_or(NOBODY, |it| it.host);
        self.threads.insert(thread.clone(), Thread::of(host, false));
        self.deliver_early(&thread, follow_up);
    }

    fn deliver_early(&mut self, thread: &str, follow_up: &mut FollowUp) {
        let (own, rest) = std::mem::take(&mut self.early)
            .into_iter()
            .partition::<Vec<_>, _>(|early| early.thread == thread);
        self.early = rest;
        for early in own {
            self.sent_by_codex(early.message, follow_up);
        }
    }

    fn deliver(&mut self, host: HostId, message: &Value) {
        if let Some(id) = message.get("id") {
            self.asked.insert(id.to_string(), host);
        }
        self.tell(host, message);
    }

    /// Passes on what Codex says or asks.
    fn sent_by_codex(&mut self, message: Value, follow_up: &mut FollowUp) {
        let params = &message["params"];
        let thread = [
            &params["threadId"],
            &params["conversationId"],
            &params["thread"]["id"],
        ]
        .into_iter()
        .find_map(Value::as_str)
        .map(str::to_string);
        let Some(thread) = thread else {
            if let Some(id) = message.get("id") {
                follow_up.refused.push(id.clone());
                return;
            }
            for host in self.hosts.keys() {
                self.tell(*host, &message);
            }
            return;
        };
        let turn = params["turn"]["id"].as_str().map(str::to_string);
        match message["method"].as_str().unwrap_or_default() {
            "turn/started" => {
                if let Some(thread) = self.threads.get_mut(&thread) {
                    thread.turn = turn;
                }
            }
            "turn/completed" => {
                if let Some(thread) = self.threads.get_mut(&thread) {
                    if thread.turn == turn || turn.is_none() {
                        thread.turn = None;
                    }
                    thread.ended_turn = turn;
                }
            }
            "serverRequest/resolved" => {
                self.asked.remove(&params["requestId"].to_string());
            }
            _ => {}
        }
        let host = self.threads.get(&thread).map(|thread| thread.host);
        if message["method"] == "thread/closed" {
            self.threads.remove(&thread);
        }
        match host {
            Some(host) => self.deliver(host, &message),
            None => self.keep_early(thread, message, follow_up),
        }
    }

    /// Keeps a message until an answer says whose conversation it is about: the one that opens it,
    /// or the one to the question asked here. What stays unknown (a conversation that was just
    /// closed) is dropped.
    fn keep_early(&mut self, thread: String, message: Value, follow_up: &mut FollowUp) {
        let is_start = |message: &Value| message["method"] == "thread/started";
        let asked = |early: &Early| early.thread == thread && !is_start(&early.message);
        if !is_start(&message) && !self.early.iter().any(asked) {
            let id = self.call(None, Value::Null, CallKind::WhoseIs(thread.clone()));
            follow_up.whose.push((id, thread.clone()));
        }
        self.early.push(Early {
            thread,
            at: Instant::now(),
            message,
        });
        let too_many = self.early.len().saturating_sub(EARLY_LINES);
        let mut index = 0;
        self.early.retain(|early| {
            index += 1;
            let keep = index > too_many && early.at.elapsed() < EARLY_LIMIT;
            if !keep {
                follow_up.refused.extend(early.message.get("id").cloned());
            }
            keep
        });
    }
}
