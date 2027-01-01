//! Whose message is whose inside the shared Codex, and what happens to a chat whose host is gone.
//!
//! Every host numbers its own requests and every message about a chat names its conversation
//! (`threadId`), so a host sees only its own answers, its own conversation and the conversations of
//! its subagents, and what concerns the whole account.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::alive::{Alive, Look, QUESTION};
use super::outbox::OutboxIn;
use super::serve::ChatRouter;
use super::{EndReason, GOODBYE, NOT_STOPPED};

pub(in crate::acp) type HostId = u64;

/// Holds the subagents whose chat is already gone until they are stopped.
pub(in crate::acp) const NOBODY: HostId = 0;

/// How long a host waits for a conversation another chat still has open before it hears that.
const TAKEN_WAIT: Duration = Duration::from_secs(5);
/// The same for one whose chat is just leaving. Shorter than the host waits for its answer
/// (`driver_codex::CODEX_RPC_TIMEOUT`).
const LEAVING_WAIT: Duration = Duration::from_secs(20);
/// How long Codex may take to stop the turn of a chat that is gone. The host waits a little longer
/// for that (`connect::LEAVE_TIMEOUT`).
const STOP_LIMIT: Duration = Duration::from_secs(8);
const INTERRUPT_AGAIN: Duration = Duration::from_secs(4);
/// How long Codex may take to close a conversation nothing runs in.
const CLOSE_LIMIT: Duration = Duration::from_secs(60);
const ANSWER_LIMIT: Duration = Duration::from_secs(10);
/// How long the messages of a conversation nobody here knows are kept: whose it is is being asked.
pub(super) const UNKNOWN_LIMIT: Duration = Duration::from_secs(30);
/// Codex could not say whose it is.
pub(super) const ASK_AGAIN: Duration = Duration::from_secs(1);
/// Per conversation.
const UNKNOWN_LINES: usize = 512;
const REMEMBERED_CLOSED: usize = 256;
/// What a chat may ask about a conversation another one has open: reading it and starting a new one
/// from it change nothing there, and opening it has a wait of its own ([`Router::claim`]).
const FOR_EVERY_CHAT: [&str; 3] = ["thread/read", "thread/fork", "thread/resume"];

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
    hosts: HashMap<HostId, OutboxIn>,
    leaving: HashSet<HostId>,
    /// Those of them whose turn or conversation Codex does not end.
    stuck: HashSet<HostId>,
    calls: HashMap<u64, Call>,
    threads: HashMap<String, Thread>,
    /// Codex's open questions (approvals and the like) by id, and who was asked.
    asked: HashMap<String, HostId>,
    unknown: HashMap<String, Unknown>,
    /// The conversations closed last.
    closed: VecDeque<String>,
    /// The chat Codex spoke to last.
    spoke_to: Option<HostId>,
    /// Set once Codex must be ended although nobody else ended it.
    end: Option<EndReason>,
    codex_ended: bool,
    alive: Alive,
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
    /// The router's own question whether Codex still answers.
    StillThere,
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

/// A conversation Codex talks about that no chat has.
struct Unknown {
    since: Instant,
    messages: VecDeque<Value>,
    asked: bool,
    /// When to ask again whose it is.
    ask_again: Option<Instant>,
    /// The conversation that started it, while that one's chat is not known either.
    parent: Option<String>,
}

impl Unknown {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            messages: VecDeque::new(),
            asked: false,
            ask_again: None,
            parent: None,
        }
    }
}

/// What a chat that leaves still has in Codex.
enum Left {
    Turns(Vec<(String, String)>),
    /// An answer on its way can still open a conversation or name a turn.
    Answers,
    Threads(Vec<String>),
    Nothing,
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

    pub(super) fn join(&self, lines: OutboxIn) -> HostId {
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
            (Some(method), id) if self.is_anothers(host, method, &message["params"]) => {
                if let Some(id) = id {
                    let why = "another chat has this conversation open";
                    let answer = json!({ "id": id, "error": { "code": -32600, "message": why } });
                    self.state().tell(host, &answer);
                }
            }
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

    fn is_anothers(&self, host: HostId, method: &str, params: &Value) -> bool {
        !FOR_EVERY_CHAT.contains(&method)
            && params["threadId"].as_str().is_some_and(|thread| {
                let state = self.state();
                state.threads.get(thread).is_some_and(|it| it.host != host)
            })
    }

    /// Makes `host` the chat of `thread` before Codex is asked to open it.
    ///
    /// A conversation another chat just left is waited for: Codex would let this one join it as
    /// it is loaded, with the other chat's variables and permissions. One another chat really has
    /// open is refused as Codex refuses it to a second program.
    fn claim(&self, host: HostId, thread: &str) -> Result<(), Value> {
        let since = Instant::now();
        let refused = |why: String| Err(json!({ "code": -32600, "message": why }));
        let mut state = self.state();
        loop {
            let holder = state.threads.get(thread).map(|thread| thread.host);
            let (limit, why) = match holder {
                None => {
                    state.open(thread, host, true);
                    return Ok(());
                }
                Some(holder) if holder == host => return Ok(()),
                // Once nobody works, Codex is ended within seconds, and this chat goes on in the next one.
                Some(holder)
                    if state.stuck.contains(&holder)
                        && state.end.is_none()
                        && state.others_work(holder) =>
                {
                    return refused(NOT_STOPPED.to_string());
                }
                Some(holder) if state.leaving.contains(&holder) => {
                    (LEAVING_WAIT, NOT_STOPPED.to_string())
                }
                Some(_) => (
                    TAKEN_WAIT,
                    format!("thread {thread} already has an active writer in another chat"),
                ),
            };
            let Some(left) = limit.checked_sub(since.elapsed()) else {
                return refused(why);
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
        self.change(|state, follow_up| {
            state.alive.said_something();
            if message.get("method").is_some() {
                state.sent_by_codex(message, follow_up);
            } else {
                state.answered_by_codex(message, follow_up);
            }
        })
    }

    /// Called every now and then: asks again, and gives up on what nobody could say. Answers as
    /// [`Self::from_codex`] does.
    pub(super) fn tick(&self, now: Instant) -> bool {
        self.change(|state, follow_up| state.look_at_unknown(now, follow_up))
    }

    fn change(&self, change: impl FnOnce(&mut State, &mut FollowUp)) -> bool {
        let (follow_up, stray) = {
            let mut state = self.state();
            let mut follow_up = FollowUp::default();
            change(&mut state, &mut follow_up);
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
    ///
    /// CDXC:AgentProviders 2026-12-28 WHY:
    /// A chat's own Codex was killed when it did not stop a turn. Here that would stop the others too, and a turn that was only forgotten ran on with nobody to stop it, while the chat came back into it. So the conversation stays taken for as long as its turn runs. After `STOP_LIMIT` Codex is ended as soon as no other chat works in it: every chat comes back by itself, and none loses anything. Until then the chat that wants to go on hears why it can't; when no other chat works it waits those seconds instead ([`Self::claim`]).
    pub(super) fn leave(&self, host: HostId) {
        self.state().leaving.insert(host);
        let since = Instant::now();
        loop {
            // A subagent can still show up while its chat's own turn is being stopped, and the
            // answer that opens a conversation can come long after its chat is gone.
            let left = self.state().left_of(host);
            match left {
                Left::Turns(turns) => {
                    for (thread, turn) in turns {
                        self.own_call(
                            "turn/interrupt",
                            json!({ "threadId": thread, "turnId": turn }),
                            CallKind::Other,
                        );
                    }
                    self.wait(INTERRUPT_AGAIN, |state| {
                        state.running_turns(host).is_empty()
                    });
                }
                Left::Answers => {
                    self.wait(INTERRUPT_AGAIN, |state| !state.awaits_news(host));
                }
                Left::Threads(threads) => {
                    self.refuse_questions_to(host);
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
                }
                Left::Nothing => {
                    self.changed.notify_all();
                    return;
                }
            }
            self.look_at_leaving(host, since.elapsed());
        }
    }

    /// Whether Codex takes too long to end what `host` left behind, and what follows from it.
    fn look_at_leaving(&self, host: HostId, waited: Duration) {
        let mut state = self.state();
        let limit = if state.running_turns(host).is_empty() {
            CLOSE_LIMIT
        } else {
            STOP_LIMIT
        };
        if waited < limit || matches!(state.left_of(host), Left::Nothing) {
            return;
        }
        if state.stuck.insert(host) {
            super::serve::log("Codex does not stop the turn of a chat that is gone");
        }
        if state.end.is_none() && !state.others_work(host) {
            state.end = Some(EndReason::NotStopped);
        }
        drop(state);
        self.changed.notify_all();
    }

    /// Called twice a second or so, `passed` after the last time; says whether Codex is to be asked if
    /// it still answers ([`Self::ask_if_there`]).
    pub(super) fn look_whether_alive(&self, passed: Duration) -> bool {
        let mut state = self.state();
        match state.alive.look(passed) {
            Look::Fine => false,
            Look::Ask => true,
            Look::Frozen => {
                state.end.get_or_insert(EndReason::Frozen);
                false
            }
        }
    }

    /// Waits as long as Codex reads nothing.
    pub(super) fn ask_if_there(&self) {
        self.own_call(QUESTION, json!({ "limit": 1 }), CallKind::StillThere);
    }

    /// Why Codex has to be ended, once it has to.
    pub(super) fn must_end(&self) -> Option<EndReason> {
        self.state().end
    }

    /// Tells every chat that Codex is ended on purpose: none of them made it crash.
    pub(super) fn say_goodbye(&self, why: EndReason) {
        let state = self.state();
        for host in state.hosts.keys() {
            state.tell(
                *host,
                &json!({ "method": GOODBYE, "params": { "why": why } }),
            );
        }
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
        state.unknown.clear();
        drop(state);
        self.changed.notify_all();
    }
}

impl ChatRouter for Router {
    fn join(&self, lines: OutboxIn) -> HostId {
        self.join(lines)
    }
    fn from_host(&self, host: HostId, line: &str) {
        self.from_host(host, line);
    }
    fn from_agent(&self, line: &str) -> bool {
        self.from_codex(line)
    }
    fn tick(&self, now: Instant) -> bool {
        self.tick(now)
    }
    fn leave(&self, host: HostId) {
        self.leave(host);
    }
    fn look_whether_alive(&self, passed: Duration) -> bool {
        self.look_whether_alive(passed)
    }
    fn ask_if_there(&self) {
        self.ask_if_there();
    }
    fn must_end(&self) -> Option<EndReason> {
        self.must_end()
    }
    fn say_goodbye(&self, why: EndReason) {
        self.say_goodbye(why);
    }
    fn close_agent(&self) {
        self.close_codex();
    }
    fn agent_ended(&self) {
        self.codex_ended();
    }
}

impl State {
    fn call(&mut self, host: Option<HostId>, id: Value, kind: CallKind) -> u64 {
        self.next_call += 1;
        self.calls.insert(self.next_call, Call { host, id, kind });
        self.next_call
    }

    /// One that is leaving only waits for the end of its connection.
    fn tell(&self, host: HostId, message: &Value) {
        if let Some(lines) = self
            .hosts
            .get(&host)
            .filter(|_| !self.leaving.contains(&host))
        {
            lines.send(message.to_string());
        }
    }

    fn open(&mut self, thread: &str, host: HostId, opening: bool) {
        self.closed.retain(|closed| closed != thread);
        self.threads
            .insert(thread.to_string(), Thread::of(host, opening));
    }

    fn close(&mut self, thread: &str) {
        self.threads.remove(thread);
        self.closed.retain(|closed| closed != thread);
        self.closed.push_back(thread.to_string());
        if self.closed.len() > REMEMBERED_CLOSED {
            self.closed.pop_front();
        }
    }

    /// The first thing to end for `host`, which is gone; once there is nothing, it is forgotten.
    fn left_of(&mut self, host: HostId) -> Left {
        if !self.codex_ended {
            let turns = self.running_turns(host);
            if !turns.is_empty() {
                return Left::Turns(turns);
            }
            if self.awaits_news(host) {
                return Left::Answers;
            }
            let threads = self.threads_of(host);
            if !threads.is_empty() {
                return Left::Threads(threads);
            }
        }
        self.leaving.remove(&host);
        self.stuck.remove(&host);
        self.hosts.remove(&host);
        Left::Nothing
    }

    /// Whether a turn of another chat runs, one that Codex would stop if it were asked.
    fn others_work(&self, host: HostId) -> bool {
        let counts = |other: HostId| other != host && !self.stuck.contains(&other);
        self.threads
            .values()
            .any(|thread| thread.turn.is_some() && counts(thread.host))
            || self.calls.values().any(|call| {
                matches!(call.kind, CallKind::StartsTurn(_)) && call.host.is_some_and(counts)
            })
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
        self.alive
            .answered(matches!(call.kind, CallKind::StillThere));
        let Some(host) = call.host else {
            match call.kind {
                CallKind::WhoseIs(thread) => self.told_whose(thread, &answer, follow_up),
                // No `thread/closed` will come. (`notSubscribed` is a loaded one, which closes.)
                CallKind::LetsGo(thread) if answer["result"]["status"] == "notLoaded" => {
                    self.close(&thread);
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
                    match self.threads.get_mut(id) {
                        Some(thread) => thread.opening = false,
                        None => self.open(id, host, false),
                    }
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
            CallKind::WhoseIs(_) | CallKind::LetsGo(_) | CallKind::StillThere | CallKind::Other => {
            }
        }
        answer["id"] = call.id;
        self.tell(host, &answer);
        if let Some(thread) = opened {
            self.deliver_kept(&thread, follow_up);
        }
    }

    fn ask_whose(&mut self, thread: &str, follow_up: &mut FollowUp) {
        let Some(unknown) = self.unknown.get_mut(thread) else {
            return;
        };
        unknown.asked = true;
        unknown.ask_again = None;
        let id = self.call(None, Value::Null, CallKind::WhoseIs(thread.to_string()));
        follow_up.whose.push((id, thread.to_string()));
    }

    /// Gives a subagent to the chat of the conversation that started it.
    ///
    /// CDXC:AgentProviders 2026-12-28 WHY:
    /// Codex tells its client about a subagent's work without ever saying that it started one: measured with codex-cli 0.180.0, there is no `thread/started` for it, and the parent's tool call names it only after its first messages. Such a subagent asked its questions of nobody and worked on after its chat was closed. `thread/read` names the parent, so Codex is asked about every conversation nobody here knows.
    fn told_whose(&mut self, thread: String, answer: &Value, follow_up: &mut FollowUp) {
        if self.threads.contains_key(&thread) {
            return;
        }
        let Some(unknown) = self.unknown.get_mut(&thread) else {
            return;
        };
        if answer.get("error").is_some() {
            unknown.ask_again = Some(Instant::now() + ASK_AGAIN);
            return;
        }
        let about = &answer["result"]["thread"];
        let parent = about["parentThreadId"].as_str().map(str::to_string);
        let Some(parent) = parent.filter(|_| about["status"]["type"] != "notLoaded") else {
            // Closed again, or one that a chat opens itself; that chat's answer comes before
            // anything it starts. So what this one started has no chat any more.
            self.adopt_children(&thread, NOBODY, follow_up);
            return;
        };
        if let Some(host) = self.threads.get(&parent).map(|it| it.host) {
            self.adopt(&thread, host, follow_up);
        } else if self.closed.contains(&parent) {
            self.adopt(&thread, NOBODY, follow_up);
        } else {
            // A subagent of a subagent, and Codex was not asked about that one yet or did not
            // answer yet.
            unknown.parent = Some(parent.clone());
            let above = self
                .unknown
                .entry(parent.clone())
                .or_insert_with(Unknown::new);
            if !above.asked {
                self.ask_whose(&parent, follow_up);
            }
        }
    }

    fn adopt(&mut self, thread: &str, host: HostId, follow_up: &mut FollowUp) {
        self.open(thread, host, false);
        self.deliver_kept(thread, follow_up);
    }

    /// Gives a conversation's chat what Codex said before anyone knew whose it is.
    fn deliver_kept(&mut self, thread: &str, follow_up: &mut FollowUp) {
        let host = self.threads.get(thread).map_or(NOBODY, |it| it.host);
        if let Some(unknown) = self.unknown.remove(thread) {
            for message in unknown.messages {
                self.sent_by_codex(message, follow_up);
            }
        }
        self.adopt_children(thread, host, follow_up);
    }

    fn adopt_children(&mut self, parent: &str, host: HostId, follow_up: &mut FollowUp) {
        let children: Vec<String> = self
            .unknown
            .iter()
            .filter(|(_, it)| it.parent.as_deref() == Some(parent))
            .map(|(id, _)| id.clone())
            .collect();
        for child in children {
            self.adopt(&child, host, follow_up);
        }
    }

    fn look_at_unknown(&mut self, now: Instant, follow_up: &mut FollowUp) {
        self.unknown.retain(|_, unknown| {
            let keep = now.saturating_duration_since(unknown.since) < UNKNOWN_LIMIT;
            if !keep {
                // Codex waits for these; a refusal is an answer it can work with.
                let questions = unknown.messages.iter().filter_map(|it| it.get("id"));
                follow_up.refused.extend(questions.cloned());
            }
            keep
        });
        let due: Vec<String> = self
            .unknown
            .iter()
            .filter(|(_, it)| it.ask_again.is_some_and(|at| at <= now))
            .map(|(id, _)| id.clone())
            .collect();
        for thread in due {
            self.ask_whose(&thread, follow_up);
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
            // CDXC:AgentProviders 2026-12-28 WHY: Codex reports the account's usage with every step of a turn, and each host hands it to gxserver, which would then hear it once per open chat. Only the chat that works needs it, as with a Codex of its own (acp/live_rate_limits.rs): Codex speaks of its turn right before.
            if message["method"] == "account/rateLimits/updated" {
                let working = self.spoke_to.filter(|host| self.hosts.contains_key(host));
                if let Some(host) = working.or_else(|| self.hosts.keys().next().copied()) {
                    self.tell(host, &message);
                }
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
            self.close(&thread);
            if host.is_none() {
                self.unknown.remove(&thread);
                self.adopt_children(&thread, NOBODY, follow_up);
                return;
            }
        }
        match host {
            Some(host) => {
                self.spoke_to = Some(host);
                self.deliver(host, &message);
            }
            None => self.keep(thread, message, follow_up),
        }
    }

    /// Keeps a message until an answer says whose conversation it is about: the one that opens it,
    /// or the one to the question asked here.
    fn keep(&mut self, thread: String, message: Value, follow_up: &mut FollowUp) {
        let is_start = message["method"] == "thread/started";
        let unknown = self
            .unknown
            .entry(thread.clone())
            .or_insert_with(Unknown::new);
        unknown.messages.push_back(message);
        if unknown.messages.len() > UNKNOWN_LINES {
            // A question stays as long as there is anything else to drop.
            let is_news = |it: &Value| it.get("id").is_none();
            let oldest = unknown.messages.iter().position(is_news).unwrap_or(0);
            let dropped = unknown.messages.remove(oldest);
            follow_up
                .refused
                .extend(dropped.and_then(|it| it.get("id").cloned()));
        }
        // A chat hears that its own new conversation started just before or after its answer.
        if !is_start && !unknown.asked {
            self.ask_whose(&thread, follow_up);
        }
    }
}
