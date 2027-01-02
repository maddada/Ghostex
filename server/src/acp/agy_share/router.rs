//! Whose message is whose inside the shared `agy`, and what a chat that is gone leaves behind.
//!
//! Every host numbers its own requests, and every message about a chat names its conversation
//! (`sessionId`; a subagent's carry its chat's), so a host sees only its own answers and its own
//! conversation. What names no conversation is nobody's: it is not passed on.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Write;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::shells::Shells;
use super::tool_servers;
use crate::acp::codex_share::alive::{Alive, Look};
use crate::acp::codex_share::outbox::OutboxIn;
use crate::acp::codex_share::router::HostId;
use crate::acp::codex_share::serve::{log, ChatRouter};
use crate::acp::codex_share::{EndReason, GOODBYE};

/// Sent only after agy has confirmed closure and the old tool servers have stopped.
pub(super) const CLOSED: &str = "ghostex/closed";

/// How long a host waits for a conversation another chat still has open before it hears that.
const TAKEN_WAIT: Duration = Duration::from_secs(5);
/// The same for one whose chat is just leaving. Shorter than the host waits for its answer
/// (`host/transport.rs`).
const LEAVING_WAIT: Duration = Duration::from_secs(20);
/// How long agy may take to close a conversation. It takes a few milliseconds.
const CLOSE_LIMIT: Duration = Duration::from_secs(15);
const CLOSE_AGAIN: Duration = Duration::from_secs(5);
/// Messages kept while it is not known yet which chat a new conversation belongs to.
const KEPT_MESSAGES: usize = 512;
/// A request agy does not know: it refuses it at once, also while turns run.
const QUESTION: &str = "ghostex/areYouThere";
const NOT_FOUND: i64 = -32002;
/// ACP's "Authentication required".
const SIGNED_OUT: i64 = -32000;

const NOT_STOPPED: &str = "Antigravity didn't close this chat yet, and other chats are working in the same Antigravity. Ghostex starts Antigravity again as soon as they are done. Send your message again then.";

pub(super) struct AgyRouter {
    state: Mutex<State>,
    changed: Condvar,
    agy: Mutex<Option<Box<dyn Write + Send>>>,
    /// What agy answered to `initialize`; every host asks the same.
    begun: Value,
    shells: Shells,
    /// Ends the tool servers of one mark.
    end_servers: Box<dyn Fn(&str) + Send + Sync>,
}

#[derive(Default)]
struct State {
    next_call: u64,
    next_host: HostId,
    hosts: HashMap<HostId, Host>,
    leaving: HashSet<HostId>,
    moving: HashSet<HostId>,
    /// Those of them whose conversation agy does not close.
    stuck: HashSet<HostId>,
    calls: HashMap<u64, Call>,
    conversations: HashMap<String, Conversation>,
    /// agy's open questions (approvals and the like) by id, and who was asked.
    asked: HashMap<String, Asked>,
    kept: VecDeque<(String, Value)>,
    /// agy said that nobody is signed in: a chat that starts now needs an agy that looks again.
    signed_out: bool,
    end: Option<EndReason>,
    ended: bool,
    alive: Alive,
}

struct Host {
    lines: OutboxIn,
    variables: BTreeMap<String, String>,
    /// Ends the names of this chat's tool servers ([`AgyRouter::own_servers`]).
    suffix: String,
}

struct Conversation {
    host: HostId,
    /// agy closed it; it is free once the chat's tool servers are gone too.
    closed: bool,
}

struct Asked {
    host: HostId,
    method: String,
}

struct Call {
    /// `None` for the router's own.
    host: Option<HostId>,
    id: Value,
    kind: CallKind,
}

enum CallKind {
    /// Opens a conversation; the id is known unless it is a new one.
    Opens(Option<String>),
    Prompt,
    Closes(String),
    StillThere,
    Other,
}

/// What a chat that leaves still has in agy.
enum Left {
    /// An answer on its way can still open a conversation.
    Opening,
    Open(Vec<String>),
    /// Only its tool servers, if any.
    Closed,
}

impl AgyRouter {
    pub(super) fn new(
        agy: Box<dyn Write + Send>,
        begun: Value,
        shells: Shells,
        end_servers: impl Fn(&str) + Send + Sync + 'static,
    ) -> Self {
        Self {
            state: Mutex::default(),
            changed: Condvar::new(),
            agy: Mutex::new(Some(agy)),
            begun,
            shells,
            end_servers: Box::new(end_servers),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Never called while the state is held: agy may only read again once we read from it. Says
    /// whether agy was there to take it.
    fn to_agy(&self, message: &Value) -> bool {
        let mut line = message.to_string();
        line.push('\n');
        let mut agy = self.agy.lock().unwrap_or_else(|p| p.into_inner());
        agy.as_mut().is_some_and(|agy| {
            let written = agy.write_all(line.as_bytes()).and_then(|()| agy.flush());
            written.is_ok()
        })
    }

    fn own_call(&self, method: &str, params: Value, kind: CallKind) {
        let id = self.state().call(None, Value::Null, kind);
        self.to_agy(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }

    fn request(&self, host: HostId, id: Value, mut message: Value) {
        let method = message["method"].as_str().unwrap_or_default().to_string();
        let conversation = message["params"]["sessionId"].as_str().map(str::to_string);
        let refuse = |code: i64, why: &str| {
            let error = json!({ "code": code, "message": why });
            let answer = json!({ "jsonrpc": "2.0", "id": id, "error": error });
            self.state().tell(host, &answer);
        };
        let kind = match (method.as_str(), conversation) {
            ("initialize", _) => {
                let answer = json!({ "jsonrpc": "2.0", "id": id, "result": self.begun });
                self.state().tell(host, &answer);
                return;
            }
            // The copy is a new conversation; the one it is made from stays whose it is.
            ("session/new" | "session/fork", _) => CallKind::Opens(None),
            ("session/resume" | "session/load", Some(conversation)) => {
                if let Err(why) = self.claim(host, &conversation) {
                    return refuse(NOT_FOUND, &why);
                }
                let variables = self.state().variables_of(host);
                if let Err(why) = self.shells.open(&conversation, &variables) {
                    self.state().conversations.remove(&conversation);
                    return refuse(NOT_FOUND, &why);
                }
                CallKind::Opens(Some(conversation))
            }
            (_, Some(conversation)) if !self.state().is_of(&conversation, host) => {
                return refuse(NOT_FOUND, "Session not found");
            }
            ("session/prompt", Some(_)) => CallKind::Prompt,
            ("session/close", Some(conversation)) => CallKind::Closes(conversation),
            (_, Some(_)) => CallKind::Other,
            // It would be for all chats: a sign-in, a sign-out, the list of conversations.
            (_, None) => return refuse(-32601, "not in a shared Antigravity"),
        };
        if matches!(kind, CallKind::Opens(_)) {
            self.own_servers(host, &mut message["params"]);
        }
        let is_message = matches!(kind, CallKind::Prompt);
        message["id"] = json!(self.state().call(Some(host), id.clone(), kind));
        if self.to_agy(&message) && is_message {
            self.state().tell(host, &super::taken(&id));
        }
    }

    /// Fits the tool servers a chat brings along (Ghostex's own) for the shared `agy`.
    ///
    /// CDXC:AgentProviders 2027-01-01 WHY:
    /// Two servers of one name: agy gives the second a name of its own making and refuses the first name there ("tool … is not enabled for server ghostex"), so which chat could use its tools under the name it was told depended on who came first. So each chat's have a name that is the same at every start. They also begin in the folder of `agy` itself, where a relative path in a tool call means something else than in the chat's folder, and carry a mark (`tool_servers.rs`). Checked with agy 1.6.7.
    fn own_servers(&self, host: HostId, params: &mut Value) {
        let suffix = self.state().suffix_of(host);
        let folder = params["cwd"].as_str().unwrap_or("/").to_string();
        let mark = tool_servers::mark_of(host);
        let servers = params["mcpServers"].as_array_mut();
        for server in servers.into_iter().flatten() {
            if let Some(name) = server["name"].as_str() {
                server["name"] = json!(format!("{name}{suffix}"));
            }
            let Some(command) = server["command"].as_str().map(str::to_string) else {
                continue;
            };
            let mut args = vec![
                json!("-c"),
                json!(r#"cd -- "$0" 2>/dev/null; exec "$@""#),
                json!(folder),
                json!(command),
            ];
            args.extend(server["args"].as_array().cloned().unwrap_or_default());
            server["command"] = json!("/bin/sh");
            server["args"] = json!(args);
            let mut env = server["env"].as_array().cloned().unwrap_or_default();
            env.push(json!({ "name": tool_servers::MARK, "value": mark }));
            server["env"] = json!(env);
        }
    }

    /// Makes `host` the chat of `conversation` before agy is asked to open it. agy would let a
    /// second one join without a word, and both would get every message.
    fn claim(&self, host: HostId, conversation: &str) -> Result<(), String> {
        let since = Instant::now();
        let mut state = self.state();
        loop {
            let (limit, why) = match state.conversations.get(conversation).map(|it| it.host) {
                holder if holder.is_none_or(|holder| holder == host) => {
                    state.own(conversation, host);
                    return Ok(());
                }
                Some(holder)
                    if state.stuck.contains(&holder)
                        && state.end.is_none()
                        && state.others_work(holder) =>
                {
                    return Err(NOT_STOPPED.to_string());
                }
                Some(holder) if state.leaving.contains(&holder) => (LEAVING_WAIT, NOT_STOPPED),
                _ => (TAKEN_WAIT, "This conversation is open in another chat."),
            };
            if state.ended {
                return Err("Antigravity ended.".to_string());
            }
            let Some(left) = limit.checked_sub(since.elapsed()) else {
                return Err(why.to_string());
            };
            state = self
                .changed
                .wait_timeout(state, left.min(Duration::from_secs(1)))
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
    }

    /// An answer to a question of agy's, taken only from the chat that was asked.
    fn answer(&self, host: HostId, id: &Value, message: &Value) {
        let asked = {
            let mut state = self.state();
            let own = state
                .asked
                .get(&id.to_string())
                .is_some_and(|asked| asked.host == host);
            own && state.asked.remove(&id.to_string()).is_some()
        };
        if asked {
            self.to_agy(message);
        }
    }

    /// Questions nobody can answer any more.
    fn cancel(&self, questions: Vec<(Value, String)>) {
        for (id, method) in questions {
            let mut answer = json!({ "jsonrpc": "2.0", "id": id });
            match method.as_str() {
                "session/request_permission" => {
                    answer["result"] = json!({ "outcome": { "outcome": "cancelled" } });
                }
                "elicitation/create" => answer["result"] = json!({ "action": "cancel" }),
                _ => answer["error"] = json!({ "code": -32601, "message": "The chat is closed." }),
            }
            self.to_agy(&answer);
        }
    }

    /// Waits until `done`, agy ended or the time is up.
    fn wait(&self, limit: Duration, done: impl Fn(&State) -> bool) {
        let state = self.state();
        let _ = self
            .changed
            .wait_timeout_while(state, limit, |state| !state.ended && !done(state))
            .unwrap_or_else(|p| p.into_inner());
    }

    /// Whether agy takes too long to close what `host` left behind, and what follows from it: agy
    /// is ended immediately for a move. For ordinary closes other replies can finish first.
    pub(super) fn look_at_leaving(&self, host: HostId, waited: Duration) {
        let mut state = self.state();
        if waited < CLOSE_LIMIT || state.ended {
            return;
        }
        if state.stuck.insert(host) {
            log("Antigravity does not close the conversation of a chat that is gone");
        }
        if state.end.is_none() && (state.moving.contains(&host) || !state.others_work(host)) {
            state.end = Some(EndReason::NotStopped);
        }
        drop(state);
        self.changed.notify_all();
    }
}

impl ChatRouter for AgyRouter {
    fn join(&self, lines: OutboxIn) -> HostId {
        let mut state = self.state();
        state.next_host += 1;
        let host = state.next_host;
        // An agy that ended meanwhile: the sender is dropped here, which ends the connection.
        if !state.ended {
            let (variables, suffix) = (BTreeMap::new(), format!("-chat{host}"));
            state.hosts.insert(
                host,
                Host {
                    lines,
                    variables,
                    suffix,
                },
            );
        }
        host
    }

    fn from_host(&self, host: HostId, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let id = message.get("id").cloned().filter(|id| !id.is_null());
        match (message["method"].as_str(), id) {
            (Some(super::LEAVE), None) => {
                self.state().moving.insert(host);
            }
            (Some(super::CHAT), None) => {
                self.state().introduce(host, &message["params"]);
            }
            (Some(_), Some(id)) => self.request(host, id, message),
            (Some(_), None) => {
                let conversation = message["params"]["sessionId"].as_str().unwrap_or_default();
                let is_own = self.state().is_of(conversation, host);
                if is_own {
                    self.to_agy(&message);
                }
            }
            (None, Some(id)) => self.answer(host, &id, &message),
            (None, None) => {}
        }
    }

    fn from_agent(&self, line: &str) -> bool {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return false;
        };
        let mut unanswered = Vec::new();
        {
            let mut state = self.state();
            state.alive.said_something();
            if message.get("method").is_some() {
                state.sent_by_agy(message, &mut unanswered);
            } else {
                state.answered_by_agy(message, &self.shells, &mut unanswered);
            }
        }
        self.changed.notify_all();
        self.cancel(unanswered);
        false
    }

    fn tick(&self, _now: Instant) -> bool {
        false
    }

    /// CDXC:AgentProviders 2027-01-01 WHY: with an agy of its own a closed, slept or killed chat stopped because its agy went with it. `session/close` does that here: it ends the turn and the commands the chat left in the background (checked with agy 1.6.7). The conversation is free only when agy said so and the chat's tool servers are gone, so the chat that comes back never meets its old self, and no message reaches two of them.
    fn leave(&self, host: HostId) {
        self.state().leaving.insert(host);
        let since = Instant::now();
        loop {
            let (left, questions) = {
                let mut state = self.state();
                (state.left_of(host), state.questions_to(host))
            };
            self.cancel(questions);
            match left {
                Left::Opening => self.wait(CLOSE_AGAIN, |state| !state.is_opening(host)),
                Left::Open(conversations) => {
                    for conversation in conversations {
                        self.own_call(
                            "session/close",
                            json!({ "sessionId": conversation }),
                            CallKind::Closes(conversation),
                        );
                    }
                    self.wait(CLOSE_AGAIN, |state| {
                        !matches!(state.left_of(host), Left::Open(_))
                    });
                }
                Left::Closed => {
                    let ended = self.state().ended;
                    if !ended {
                        (self.end_servers)(&tool_servers::mark_of(host));
                    }
                    for conversation in self.state().forget(host) {
                        self.shells.close(&conversation);
                    }
                    self.changed.notify_all();
                    return;
                }
            }
            self.look_at_leaving(host, since.elapsed());
        }
    }

    fn look_whether_alive(&self, passed: Duration) -> bool {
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

    fn ask_if_there(&self) {
        self.own_call(QUESTION, json!({}), CallKind::StillThere);
    }

    fn must_end(&self) -> Option<EndReason> {
        self.state().end
    }

    fn takes_no_more(&self) -> bool {
        self.state().signed_out
    }

    fn say_goodbye(&self, why: EndReason) {
        let state = self.state();
        let goodbye = json!({ "jsonrpc": "2.0", "method": GOODBYE, "params": { "why": why } });
        for host in state.hosts.keys() {
            state.tell(*host, &goodbye);
        }
    }

    fn close_agent(&self) {
        *self.agy.lock().unwrap_or_else(|p| p.into_inner()) = None;
        self.shells.remove();
    }

    fn agent_crashed(&self) {
        super::identity::note_crash();
    }

    fn agent_ended(&self) {
        let mut state = self.state();
        state.ended = true;
        state.hosts.clear();
        state.calls.clear();
        state.kept.clear();
        drop(state);
        self.changed.notify_all();
        self.shells.remove();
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
        if self.leaving.contains(&host) {
            return;
        }
        if let Some(host) = self.hosts.get(&host) {
            host.lines.send(message.to_string());
        }
    }

    /// Takes the chat's own variables, and names its tool servers after the chat.
    fn introduce(&mut self, host: HostId, variables: &Value) {
        let Some(host) = self.hosts.get_mut(&host) else {
            return;
        };
        host.variables = serde_json::from_value(variables.clone()).unwrap_or_default();
        if let Some(chat) = host.variables.get("GHOSTEX_GLOBAL_SESSION_REF") {
            let hash = Sha256::digest(chat.as_bytes());
            let short: String = hash.iter().take(4).map(|b| format!("{b:02x}")).collect();
            host.suffix = format!("-{short}");
        }
        let tools = format!("{}{}", crate::ghostex_tools::MCP_SERVER_NAME, host.suffix);
        host.variables
            .insert(super::TOOLS_NAME_ENV.to_string(), tools);
    }

    fn variables_of(&self, host: HostId) -> BTreeMap<String, String> {
        self.hosts
            .get(&host)
            .map(|host| host.variables.clone())
            .unwrap_or_default()
    }

    fn suffix_of(&self, host: HostId) -> String {
        self.hosts
            .get(&host)
            .map(|host| host.suffix.clone())
            .unwrap_or_default()
    }

    fn own(&mut self, conversation: &str, host: HostId) {
        let closed = false;
        self.conversations
            .insert(conversation.to_string(), Conversation { host, closed });
    }

    fn is_of(&self, conversation: &str, host: HostId) -> bool {
        self.conversations
            .get(conversation)
            .is_some_and(|it| it.host == host && !it.closed)
    }

    fn is_opening(&self, host: HostId) -> bool {
        self.calls
            .values()
            .any(|call| call.host == Some(host) && matches!(call.kind, CallKind::Opens(_)))
    }

    /// Whether another chat waits for a reply that agy would still give it.
    fn others_work(&self, host: HostId) -> bool {
        self.calls.values().any(|call| {
            matches!(call.kind, CallKind::Prompt)
                && call.host.is_some_and(|other| {
                    other != host && !self.stuck.contains(&other) && !self.leaving.contains(&other)
                })
        })
    }

    fn left_of(&self, host: HostId) -> Left {
        if self.ended {
            return Left::Closed;
        }
        if self.is_opening(host) {
            return Left::Opening;
        }
        let open: Vec<String> = self
            .conversations
            .iter()
            .filter(|(_, it)| it.host == host && !it.closed)
            .map(|(id, _)| id.clone())
            .collect();
        if open.is_empty() {
            Left::Closed
        } else {
            Left::Open(open)
        }
    }

    /// Takes what agy asked `host` and nobody answered.
    fn questions_to(&mut self, host: HostId) -> Vec<(Value, String)> {
        let of_host = |(id, asked): (&String, &Asked)| (asked.host == host).then(|| id.clone());
        let ids: Vec<String> = self.asked.iter().filter_map(of_host).collect();
        ids.into_iter()
            .filter_map(|id| {
                let asked = self.asked.remove(&id)?;
                Some((serde_json::from_str(&id).ok()?, asked.method))
            })
            .collect()
    }

    /// Forgets `host`, whose conversations are free now.
    fn forget(&mut self, host: HostId) -> Vec<String> {
        let own = |it: &Conversation| it.host == host;
        let conversations = self
            .conversations
            .iter()
            .filter(|(_, it)| own(it))
            .map(|(id, _)| id.clone())
            .collect();
        self.conversations.retain(|_, it| !own(it));
        self.calls.retain(|_, call| call.host != Some(host));
        self.leaving.remove(&host);
        self.moving.remove(&host);
        self.stuck.remove(&host);
        if let Some(host) = self.hosts.remove(&host) {
            host.lines
                .send(json!({"jsonrpc": "2.0", "method": CLOSED}).to_string());
        }
        conversations
    }

    fn answered_by_agy(
        &mut self,
        mut answer: Value,
        shells: &Shells,
        unanswered: &mut Vec<(Value, String)>,
    ) {
        let Some(call) = answer["id"].as_u64().and_then(|id| self.calls.remove(&id)) else {
            return;
        };
        self.alive
            .answered(matches!(call.kind, CallKind::StillThere));
        if let Some(error) = answer.get("error") {
            let words = error["message"].as_str().unwrap_or_default();
            if error["code"] == SIGNED_OUT
                && crate::acp::startup_error::looks_like_auth_error(words)
            {
                self.signed_out = true;
            }
        }
        let refused = answer.get("error").is_some();
        let opens = matches!(call.kind, CallKind::Opens(_));
        match call.kind {
            CallKind::Closes(conversation) if refused || !answer["result"].is_object() => {
                if self
                    .conversations
                    .get(&conversation)
                    .is_some_and(|it| !it.closed)
                {
                    self.end = Some(EndReason::NotStopped);
                }
            }
            CallKind::Closes(conversation) => {
                if let Some(it) = self.conversations.get_mut(&conversation) {
                    it.closed = true;
                }
            }
            CallKind::Opens(Some(conversation)) if refused => {
                self.conversations.remove(&conversation);
                shells.close(&conversation);
            }
            CallKind::Opens(None) if !refused => {
                let id = answer["result"]["sessionId"].as_str().unwrap_or_default();
                let id = id.to_string();
                if let Some(host) = call.host.filter(|_| !id.is_empty()) {
                    self.own(&id, host);
                    // Before the chat knows its conversation, so before anything runs in it.
                    if let Err(why) = shells.open(&id, &self.variables_of(host)) {
                        log(&format!(
                            "a chat's commands run without its variables: {why}"
                        ));
                    }
                    let (its, rest): (VecDeque<_>, VecDeque<_>) =
                        self.kept.drain(..).partition(|(of, _)| *of == id);
                    self.kept = rest;
                    for (_, message) in its {
                        self.sent_by_agy(message, unanswered);
                    }
                }
            }
            _ => {}
        }
        if let Some(host) = call.host {
            answer["id"] = call.id;
            self.tell(host, &answer);
        }
        if opens && !self.awaits_new() {
            // No chat's after all.
            for (_, message) in std::mem::take(&mut self.kept) {
                unanswered.extend(question(&message));
            }
        }
    }

    fn awaits_new(&self) -> bool {
        self.calls
            .values()
            .any(|call| matches!(call.kind, CallKind::Opens(None)))
    }

    /// Passes on what agy says or asks about a conversation, to its chat alone.
    fn sent_by_agy(&mut self, mut message: Value, unanswered: &mut Vec<(Value, String)>) {
        if message["method"]
            .as_str()
            .is_some_and(|name| name.starts_with("ghostex/"))
        {
            unanswered.extend(question(&message));
            return;
        }
        if message["method"] == "$/cancel_request" {
            let question = message["params"]["requestId"].to_string();
            if let Some(asked) = self.asked.remove(&question) {
                self.tell(asked.host, &message);
            }
            return;
        }
        let Some(conversation) = message["params"]["sessionId"].as_str() else {
            unanswered.extend(question(&message));
            return;
        };
        let Some(host) = self.conversations.get(conversation).map(|it| it.host) else {
            if self.awaits_new() && self.kept.len() < KEPT_MESSAGES {
                self.kept.push_back((conversation.to_string(), message));
            } else {
                unanswered.extend(question(&message));
            }
            return;
        };
        if let Some((id, method)) = question(&message) {
            if self.leaving.contains(&host) || !self.hosts.contains_key(&host) {
                unanswered.push((id, method));
                return;
            }
            self.asked.insert(id.to_string(), Asked { host, method });
        }
        if let Some(host) = self.hosts.get(&host) {
            give_back_names(&mut message["params"], &host.suffix);
        }
        self.tell(host, &message);
    }
}

fn question(message: &Value) -> Option<(Value, String)> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    let method = message["method"].as_str()?;
    Some((id.clone(), method.to_string()))
}

/// The chat's host knows its tool servers by the names it gave them ([`AgyRouter::own_servers`]).
fn give_back_names(params: &mut Value, suffix: &str) {
    if suffix.is_empty() {
        return;
    }
    for part in ["toolCall", "update"] {
        let Some(call) = params.get_mut(part) else {
            continue;
        };
        let fields = [
            "/name",
            "/title",
            "/rawInput/ServerName",
            "/rawInput/serverName",
            "/rawInput/server_name",
            "/args/ServerName",
        ];
        for field in fields {
            if let Some(Value::String(text)) = call.pointer_mut(field) {
                if text.contains(suffix) {
                    *text = text.replace(suffix, "");
                }
            }
        }
    }
}
