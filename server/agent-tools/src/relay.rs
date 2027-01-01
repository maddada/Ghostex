//! One of the user's own connectors in one chat, started only when the chat uses it. It stands in
//! the connector's place under the connector's name, answers what an agent asks at its start from
//! a saved copy (relay_lists.rs), starts the real program with the first call, hands everything on
//! untouched, and stops the program after a while without a call.
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User (Q3443, "build", in t3code's shape): "Start connectors only when used" puts this relay in the place of the connectors in an agent's own settings. Every chat keeps a program of its own; one is never shared between chats. A connector can be set to start with every chat instead.
//!
//! CDXC:Connectors 2026-12-29 DECISION:
//! User (Q3531, "default-on"): "Start connectors only when used" is on by default (supersedes Q3443's off-by-default).
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! The agent can't wait for the program at its start (that is the memory this saves), so what it asks then comes from the last time the program ran. The saved copy is per agent and protocol version, because a connector may answer Claude and Codex differently, and Codex refuses a version it did not ask for. `server/discover`, the newer protocol's first question, is refused like a connector that doesn't know it would: both Claude Code 2.1.358 and Codex 0.180.0 then ask the older `initialize`, which every connector answers.
//! Messages are passed on as the bytes they came in: a screenshot is megabytes, and rebuilding a tool's schema would put its fields in another order than the model gets without the relay.
//! The agent is told only that a program ended, with its code: the program's own words can name keys and paths, and without the relay they reach the agent's log, never the model. They still go to that log.
//! SEE-ALSO: relay_program.rs (the program itself), server/src/connectors/agent/when_used.rs (who puts it in a chat, and reads what to start).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};

use crate::relay_lists::{self, Lists, ListsFile, LISTS};
use crate::relay_program::{how_it_ended, RealProgram, QUICK_STOP_WAIT};
use crate::stdio::McpStdio;

/// How long a program stays after its last call.
pub const IDLE: Duration = Duration::from_secs(10 * 60);
/// How long a program may take to start, unless its own settings give it longer: `npx` and `uvx`
/// may download it first.
pub const START_LIMIT: Duration = Duration::from_secs(120);
/// How often a call that waits for the program's start is said to be on its way.
const PROGRESS_EVERY: Duration = Duration::from_secs(5);
/// The ids of the relay's own questions to the program, and of the program's to the agent.
const OWN_ID: &str = "ghostex-relay:";
const INITIALIZE: &str = "initialize";

/// What to stand in for.
pub struct Options {
    /// The connector's name in the agent's settings.
    pub name: String,
    /// The folder of saved lists.
    pub lists: PathBuf,
    /// Stands for all the connector is started with; without one its lists aren't saved.
    pub key: Option<String>,
    pub idle: Duration,
    pub start_limit: Duration,
    /// The variables the connector's own settings give it, by name; the values are in this
    /// process's environment already.
    pub env_names: Vec<String>,
    pub command: String,
    pub args: Vec<String>,
}

impl Options {
    /// `--name <name> --lists <folder> [--key <key>] [--idle-seconds <n>] [--start-seconds <n>]
    /// [--env <NAME>]… -- <command> [args…]`.
    pub fn parse(words: &[String]) -> Option<Options> {
        let mut options = Options {
            name: String::new(),
            lists: PathBuf::new(),
            key: None,
            idle: IDLE,
            start_limit: START_LIMIT,
            env_names: Vec::new(),
            command: String::new(),
            args: Vec::new(),
        };
        let mut words = words.iter();
        while let Some(word) = words.next() {
            match word.as_str() {
                "--" => {
                    options.command = words.next()?.clone();
                    options.args = words.cloned().collect();
                    return (!options.name.is_empty()).then_some(options);
                }
                "--name" => options.name = words.next()?.clone(),
                "--lists" => options.lists = PathBuf::from(words.next()?),
                "--key" => options.key = Some(words.next()?.clone()),
                "--idle-seconds" => {
                    options.idle = Duration::from_secs(words.next()?.parse().ok()?);
                }
                "--start-seconds" => {
                    options.start_limit = Duration::from_secs(words.next()?.parse().ok()?);
                }
                "--env" => options.env_names.push(words.next()?.clone()),
                _ => return None,
            }
        }
        None
    }

    /// The arguments [`Options::parse`] reads.
    pub fn words(&self) -> Vec<String> {
        let mut words = vec![
            "--name".to_string(),
            self.name.clone(),
            "--lists".to_string(),
            self.lists.to_string_lossy().into_owned(),
            "--idle-seconds".to_string(),
            self.idle.as_secs().to_string(),
            "--start-seconds".to_string(),
            self.start_limit.as_secs().to_string(),
        ];
        if let Some(key) = &self.key {
            words.extend(["--key".to_string(), key.clone()]);
        }
        for name in &self.env_names {
            words.extend(["--env".to_string(), name.clone()]);
        }
        words.extend(["--".to_string(), self.command.clone()]);
        words.extend(self.args.iter().cloned());
        words
    }
}

/// What a message is, read without touching the rest of it.
#[derive(Default, Deserialize)]
struct Head {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    method: Option<String>,
}

struct Message {
    text: Vec<u8>,
    head: Head,
}

impl Message {
    fn all_in(text: Vec<u8>) -> Vec<Message> {
        if text.first() == Some(&b'[') {
            let batch: Vec<Box<serde_json::value::RawValue>> =
                serde_json::from_slice(&text).unwrap_or_default();
            return batch
                .into_iter()
                .flat_map(|one| Message::all_in(one.get().as_bytes().to_vec()))
                .collect();
        }
        match serde_json::from_slice::<Head>(&text) {
            Ok(head) => vec![Message { text, head }],
            Err(_) => Vec::new(),
        }
    }

    fn method(&self) -> &str {
        self.head.method.as_deref().unwrap_or_default()
    }

    fn value(&self) -> Value {
        serde_json::from_slice(&self.text).unwrap_or_default()
    }

    /// The same message under another id, everything else in its own text.
    fn with_id(&self, id: &str) -> Option<Vec<u8>> {
        let mut fields: BTreeMap<String, Box<RawValue>> =
            serde_json::from_slice(&self.text).ok()?;
        fields.insert(
            "id".to_string(),
            RawValue::from_string(id.to_string()).ok()?,
        );
        serde_json::to_vec(&fields).ok()
    }
}

enum Event {
    Client(Message),
    ClientClosed,
    /// From the program started as this number.
    Program(u64, Message),
    ProgramClosed(u64),
    /// The chat is ending.
    Stop,
}

/// Where the program is on its way to taking calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// It has not answered `initialize` yet.
    Starting,
    /// It has; the agent hasn't said that it is ready, which only happens on the very first start.
    Answered,
    Ready,
}

struct Program {
    number: u64,
    real: RealProgram,
    phase: Phase,
    started: Instant,
    /// A call was passed to it, so a list that changes now is this chat's and not every chat's.
    called: bool,
    /// What it answered so far to the relay's own questions.
    lists: Lists,
    /// The list questions still open.
    asked: HashSet<&'static str>,
}

impl Program {
    fn send(&self, text: &[u8]) {
        let line = text.trim_ascii();
        // One message is one line, whatever framing the agent sent it in.
        let mut line = if line.contains(&b'\n') {
            match serde_json::from_slice::<Value>(line) {
                Ok(value) => value.to_string().into_bytes(),
                Err(_) => return,
            }
        } else {
            line.to_vec()
        };
        line.push(b'\n');
        self.real.send(line);
    }
}

struct Relay {
    options: Options,
    out: Arc<McpStdio>,
    events: mpsc::Sender<Event>,
    stopping: Arc<AtomicBool>,
    /// The agent's own `initialize`, given to every program start.
    initialize: Option<Value>,
    /// The agent's `initialize` waits for the program: there is no saved list yet.
    initialize_open: Option<Value>,
    /// The agent said `notifications/initialized`.
    client_ready: bool,
    file: Option<ListsFile>,
    program: Option<Program>,
    programs: u64,
    /// The agent's messages that wait for the program.
    waiting: Vec<Message>,
    /// The agent's questions the program is working on, by id, and the list each asks for.
    open: HashMap<String, Option<&'static str>>,
    /// The program's own questions the agent is working on: the program's id for each by the
    /// relay's. A program that starts again counts from the same number, and must not get the answer
    /// to a question of the one before it.
    asked_agent: HashMap<String, String>,
    questions: u64,
    last_used: Instant,
    /// How often a call was said to wait for this start.
    waits_told: u32,
    /// The lists the agent has, as fingerprints.
    given: HashMap<&'static str, u64>,
    log_level: Option<Vec<u8>>,
    /// Resources the agent wants to hear about; the program stays while there are any.
    subscriptions: HashMap<String, Vec<u8>>,
}

/// Serves until the chat ends; `false` when the program did not start the first time, which the
/// agent shows as a connector that failed.
pub fn run(options: Options) -> bool {
    let out = Arc::new(McpStdio::new());
    let (events, inbox) = mpsc::channel();
    let stopping = Arc::new(AtomicBool::new(false));
    watch_for_the_end(&events, &stopping);
    {
        let (events, out) = (events.clone(), Arc::clone(&out));
        std::thread::spawn(move || {
            let mut stdin = std::io::stdin().lock();
            let mut buffer = Vec::new();
            let mut chunk = [0u8; 16 * 1024];
            loop {
                match stdin.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(read) => buffer.extend_from_slice(&chunk[..read]),
                }
                for message in out
                    .take_frames(&mut buffer)
                    .into_iter()
                    .flat_map(Message::all_in)
                {
                    if events.send(Event::Client(message)).is_err() {
                        return;
                    }
                }
            }
            let _ = events.send(Event::ClientClosed);
        });
    }
    let mut relay = Relay {
        options,
        out,
        events,
        stopping,
        initialize: None,
        initialize_open: None,
        client_ready: false,
        file: None,
        program: None,
        programs: 0,
        waiting: Vec::new(),
        open: HashMap::new(),
        asked_agent: HashMap::new(),
        questions: 0,
        last_used: Instant::now(),
        waits_told: 0,
        given: HashMap::new(),
        log_level: None,
        subscriptions: HashMap::new(),
    };
    let served = relay.serve(&inbox);
    relay.stop_program();
    served
}

/// Ends the program with the chat when the agent ends its connectors by signal.
#[cfg(unix)]
fn watch_for_the_end(events: &mpsc::Sender<Event>, stopping: &Arc<AtomicBool>) {
    // SAFETY: the set is initialised by `sigemptyset` before use; blocking the signals here, before
    // any other thread starts, leaves them to the thread that waits for them.
    let signals = unsafe {
        let mut signals: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut signals);
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::sigaddset(&mut signals, signal);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &signals, std::ptr::null_mut());
        signals
    };
    let (events, stopping) = (events.clone(), Arc::clone(stopping));
    std::thread::spawn(move || {
        let mut signal = 0;
        // SAFETY: both pointers are valid for the call.
        while unsafe { libc::sigwait(&signals, &mut signal) } != 0 {}
        stopping.store(true, Ordering::Relaxed);
        let _ = events.send(Event::Stop);
        // Still here when the relay is stuck writing to an agent that no longer reads. The
        // program's keeper ends the program then (relay_program.rs).
        std::thread::sleep(3 * QUICK_STOP_WAIT);
        std::process::exit(0);
    });
}

#[cfg(not(unix))]
fn watch_for_the_end(_events: &mpsc::Sender<Event>, _stopping: &Arc<AtomicBool>) {}

impl Relay {
    fn serve(&mut self, inbox: &mpsc::Receiver<Event>) -> bool {
        loop {
            let event = match self.next_deadline() {
                None => inbox.recv().ok(),
                Some(at) => {
                    match inbox.recv_timeout(at.saturating_duration_since(Instant::now())) {
                        Ok(event) => Some(event),
                        Err(mpsc::RecvTimeoutError::Disconnected) => None,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if !self.on_deadline() {
                                return false;
                            }
                            continue;
                        }
                    }
                }
            };
            let goes_on = match event {
                Some(Event::Client(message)) => self.on_client(message),
                Some(Event::Program(number, message)) if self.is_current(number) => {
                    self.on_program(message)
                }
                Some(Event::ProgramClosed(number)) if self.is_current(number) => {
                    self.on_program_closed()
                }
                // From a program that was stopped.
                Some(Event::Program(..) | Event::ProgramClosed(_)) => true,
                Some(Event::ClientClosed | Event::Stop) | None => {
                    // The agent, which waits no longer than this either, is ending the connector.
                    self.stopping.store(true, Ordering::Relaxed);
                    return true;
                }
            };
            if !goes_on {
                return false;
            }
        }
    }

    fn is_current(&self, number: u64) -> bool {
        self.program
            .as_ref()
            .is_some_and(|program| program.number == number)
    }

    fn next_deadline(&self) -> Option<Instant> {
        let program = self.program.as_ref()?;
        match program.phase {
            Phase::Starting => {
                let limit = program.started + self.options.start_limit;
                let told = program.started + PROGRESS_EVERY * (self.waits_told + 1);
                Some(if self.wait_tokens().next().is_some() {
                    limit.min(told)
                } else {
                    limit
                })
            }
            Phase::Answered => None,
            Phase::Ready if !program.asked.is_empty() => {
                Some(program.started + self.options.start_limit)
            }
            Phase::Ready => (self.open.is_empty()
                && self.asked_agent.is_empty()
                && self.subscriptions.is_empty())
            .then(|| self.last_used + self.options.idle),
        }
    }

    /// What the agent wants to hear progress of among the calls that wait for the program.
    fn wait_tokens(&self) -> impl Iterator<Item = Value> + '_ {
        self.waiting.iter().filter_map(|waiting| {
            waiting
                .value()
                .get_mut("params")?
                .get_mut("_meta")?
                .get_mut("progressToken")
                .map(Value::take)
        })
    }

    /// A call's time limit in the agent runs while its program starts. An agent that lets progress
    /// extend it hears that there is some.
    fn tell_waits(&mut self) {
        self.waits_told += 1;
        // Far below what the program counts from, since progress only goes up.
        let progress = f64::from(self.waits_told) / 1_000_000.0;
        for token in self.wait_tokens() {
            self.out.send(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/progress",
                "params": {
                    "progressToken": token,
                    "progress": progress,
                    "message": format!("Starting {}", self.options.name),
                },
            }));
        }
    }

    fn on_deadline(&mut self) -> bool {
        let limit = self.options.start_limit;
        if let Some(program) = self
            .program
            .as_ref()
            .filter(|program| program.phase == Phase::Starting)
        {
            if program.started.elapsed() < limit {
                self.tell_waits();
                return true;
            }
            let reason = format!("it did not answer within {} seconds", limit.as_secs());
            return self.give_up_start(&reason);
        }
        match self
            .program
            .as_mut()
            .filter(|program| !program.asked.is_empty())
        {
            // It works, but never says what it has: nothing to save.
            Some(program) => program.asked.clear(),
            None => self.stop_program(),
        }
        true
    }

    fn reply(&self, id: &Value, body: Value) {
        let mut answer = body;
        answer["jsonrpc"] = json!("2.0");
        answer["id"] = id.clone();
        self.out.send(&answer);
    }

    fn refuse(&self, id: &Value, code: i64, message: &str) {
        self.reply(id, json!({ "error": { "code": code, "message": message } }));
    }

    fn on_client(&mut self, message: Message) -> bool {
        let Some(id) = message.head.id.clone() else {
            self.on_client_notice(message);
            return true;
        };
        if message.head.method.is_none() {
            // The agent's answer to a question of the program's; none for a program that is gone.
            if let Some(answer) = self
                .asked_agent
                .remove(id.as_str().unwrap_or_default())
                .and_then(|theirs| message.with_id(&theirs))
            {
                self.last_used = Instant::now();
                if let Some(program) = &self.program {
                    program.send(&answer);
                }
            }
            return true;
        }
        match message.method() {
            INITIALIZE => return self.on_initialize(&id, &message),
            "ping" => {
                self.reply(&id, json!({ "result": {} }));
                return true;
            }
            _ if self.initialize.is_none() => {
                self.refuse(&id, -32601, "Method not found");
                return true;
            }
            "logging/setLevel" => {
                self.log_level = Some(message.text.clone());
                if self.program.is_none() {
                    self.reply(&id, json!({ "result": {} }));
                    return true;
                }
            }
            "resources/subscribe" => {
                if let Some(uri) = message.value()["params"]["uri"].as_str() {
                    self.subscriptions
                        .insert(uri.to_string(), message.text.clone());
                }
            }
            "resources/unsubscribe" => {
                if let Some(uri) = message.value()["params"]["uri"].as_str() {
                    self.subscriptions.remove(uri);
                }
            }
            method => {
                if let Some(list) = relay_lists::list_method(method) {
                    let ready = self
                        .program
                        .as_ref()
                        .is_some_and(|program| program.phase == Phase::Ready);
                    if !ready && self.answer_from_file(&id, list) {
                        return true;
                    }
                }
            }
        }
        self.pass_on(message)
    }

    /// Gives a question to the program, starting it when it isn't there.
    fn pass_on(&mut self, message: Message) -> bool {
        self.last_used = Instant::now();
        if self
            .program
            .as_ref()
            .is_some_and(|program| program.phase == Phase::Ready)
        {
            self.pass_to_ready_program(message);
            return true;
        }
        self.waiting.push(message);
        if self.program.is_none() {
            return self.start_program();
        }
        true
    }

    fn pass_to_ready_program(&mut self, message: Message) {
        let Some(program) = self.program.as_mut() else {
            return;
        };
        if let Some(id) = &message.head.id {
            let list = relay_lists::list_method(message.method());
            self.open.insert(id.to_string(), list);
            program.called |= list.is_none();
        }
        program.send(&message.text);
    }

    fn on_client_notice(&mut self, message: Message) {
        match message.method() {
            // The program gets its own with each start (`finish_start`).
            "notifications/initialized" => {
                self.client_ready = true;
                self.finish_start();
            }
            "notifications/cancelled" => {
                let cancelled = message.value()["params"]["requestId"].to_string();
                let waited = self.waiting.len();
                self.waiting.retain(|waiting| {
                    waiting
                        .head
                        .id
                        .as_ref()
                        .is_none_or(|id| id.to_string() != cancelled)
                });
                if self.waiting.len() == waited {
                    // A cancelled call gets no answer, so it isn't waited for either.
                    self.open.remove(&cancelled);
                    self.last_used = Instant::now();
                    if let Some(program) = self
                        .program
                        .as_ref()
                        .filter(|program| program.phase == Phase::Ready)
                    {
                        program.send(&message.text);
                    }
                }
            }
            _ => {
                if let Some(program) = self
                    .program
                    .as_ref()
                    .filter(|program| program.phase == Phase::Ready)
                {
                    program.send(&message.text);
                }
            }
        }
    }

    fn on_initialize(&mut self, id: &Value, message: &Message) -> bool {
        let params = message.value()["params"].take();
        let file = ListsFile::of(&self.options, &params);
        self.initialize = Some(params);
        self.client_ready = false;
        let saved = file.as_ref().and_then(ListsFile::read);
        self.file = file;
        match saved {
            Some(saved) => {
                self.reply(id, json!({ "result": announced(saved.initialize()) }));
                true
            }
            None => {
                self.initialize_open = Some(id.clone());
                self.start_program()
            }
        }
    }

    fn answer_from_file(&mut self, id: &Value, list: &'static str) -> bool {
        let Some(saved) = self.file.as_ref().and_then(ListsFile::read) else {
            return false;
        };
        if let Some(nothing) = saved.nothing_of(list) {
            self.reply(id, nothing);
            return true;
        }
        let Some(answer) = saved.answer(list) else {
            return false;
        };
        if let Some(print) = saved.fingerprint(list) {
            self.given.insert(list, print);
        }
        // The answer is `{"result":…}` or `{"error":…}` as the program wrote it.
        let mut text = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},").into_bytes();
        text.extend_from_slice(&answer.as_bytes()[1..]);
        self.out.send_text(&text);
        true
    }

    fn start_program(&mut self) -> bool {
        self.programs += 1;
        self.waits_told = 0;
        let number = self.programs;
        let events = self.events.clone();
        // A program that no longer listens is of no use, whatever its output does.
        let deaf = move || {
            let _ = events.send(Event::ProgramClosed(number));
        };
        let (command, args) = (&self.options.command, &self.options.args);
        let (real, stdout) = match RealProgram::start(command, args, deaf) {
            Ok(started) => started,
            Err(error) => return self.start_failed(&error.to_string()),
        };
        let events = self.events.clone();
        std::thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let mut line = Vec::new();
            while matches!(stdout.read_until(b'\n', &mut line), Ok(read) if read > 0) {
                let text = std::mem::take(&mut line).trim_ascii().to_vec();
                for message in Message::all_in(text) {
                    if events.send(Event::Program(number, message)).is_err() {
                        return;
                    }
                }
            }
            let _ = events.send(Event::ProgramClosed(number));
        });
        let program = Program {
            number,
            real,
            phase: Phase::Starting,
            started: Instant::now(),
            called: false,
            lists: Lists::default(),
            asked: HashSet::new(),
        };
        let question = json!({
            "jsonrpc": "2.0",
            "id": format!("{OWN_ID}{INITIALIZE}"),
            "method": INITIALIZE,
            "params": self.initialize,
        });
        program.send(question.to_string().as_bytes());
        self.program = Some(program);
        true
    }

    /// Tells everyone who waited; `false` ends the relay, when the agent waits for its start.
    fn start_failed(&mut self, reason: &str) -> bool {
        let text = format!("{} did not start: {reason}.", self.options.name);
        if self.initialize_open.take().is_some() {
            eprintln!("{text}");
            return false;
        }
        for waiting in std::mem::take(&mut self.waiting) {
            if let Some(id) = &waiting.head.id {
                self.refuse(id, -32000, &text);
            }
        }
        true
    }

    /// Whoever waits hears it first: a program that doesn't answer can take seconds to end.
    fn give_up_start(&mut self, reason: &str) -> bool {
        let goes_on = self.start_failed(reason);
        self.stop_program();
        goes_on
    }

    fn on_program(&mut self, message: Message) -> bool {
        if message.head.method.is_some() {
            match &message.head.id {
                None => self.on_program_notice(&message),
                Some(id) => self.on_program_question(&id.to_string(), &message),
            }
            return true;
        }
        let Some(id) = &message.head.id else {
            return true;
        };
        if let Some(question) = id.as_str().and_then(|id| id.strip_prefix(OWN_ID)) {
            if question == INITIALIZE {
                return self.on_started(&message);
            }
            if let Some(list) = relay_lists::list_method(question) {
                self.on_own_list(list, &message);
            }
            return true;
        }
        self.last_used = Instant::now();
        // None for a call the agent cancelled.
        if let Some(Some(list)) = self.open.remove(&id.to_string()) {
            match Lists::fingerprint_of(list, &message.text) {
                Some(print) => self.given.insert(list, print),
                None => self.given.remove(list),
            };
        }
        self.out.send_text(&message.text);
        true
    }

    /// A question of the program's, handed on under an id of the relay's.
    fn on_program_question(&mut self, theirs: &str, message: &Message) {
        self.questions += 1;
        let ours = format!("{OWN_ID}question-{}", self.questions);
        if let Some(text) = message.with_id(&json!(ours).to_string()) {
            self.asked_agent.insert(ours, theirs.to_string());
            self.out.send_text(&text);
        }
    }

    /// The program takes a question of its own back.
    fn on_program_cancels(&mut self, message: &Message) {
        let mut notice = message.value();
        let theirs = notice["params"]["requestId"].to_string();
        let ours = self
            .asked_agent
            .iter()
            .find(|(_, id)| **id == theirs)
            .map(|(ours, _)| ours.clone());
        if let Some(ours) = ours {
            self.asked_agent.remove(&ours);
            notice["params"]["requestId"] = json!(ours);
            self.out.send(&notice);
        }
    }

    fn on_program_notice(&mut self, message: &Message) {
        if message.method() == "notifications/cancelled" {
            return self.on_program_cancels(message);
        }
        let changed: Vec<&'static str> = LISTS
            .iter()
            .filter(|list| list.changed == message.method())
            .map(|list| list.method)
            .collect();
        // A program that finds its tools a moment after its start: they are what the next chat
        // should be told. After a call the change may be this chat's own.
        if let Some(program) = self
            .program
            .as_mut()
            .filter(|program| program.phase == Phase::Ready && !program.called)
        {
            ask_lists(program, &changed);
        }
        self.out.send_text(&message.text);
    }

    /// The program answered `initialize`.
    fn on_started(&mut self, message: &Message) -> bool {
        let answer = message.value();
        let Some(result) = answer.get("result").filter(|result| result.is_object()) else {
            if let Some(reason) = answer["error"]["message"].as_str() {
                eprintln!("{}: {reason}", self.options.name);
            }
            return self.give_up_start("it refused the agent's greeting");
        };
        if let Some(program) = self.program.as_mut() {
            program.lists.set_initialize(result);
            program.phase = Phase::Answered;
        }
        if let Some(id) = self.initialize_open.take() {
            self.reply(&id, json!({ "result": announced(result.clone()) }));
        }
        self.finish_start();
        true
    }

    /// Once both sides are ready: what waited goes to the program, and its lists are read.
    fn finish_start(&mut self) {
        if !self.client_ready {
            return;
        }
        let Some(program) = self
            .program
            .as_mut()
            .filter(|program| program.phase == Phase::Answered)
        else {
            return;
        };
        program.phase = Phase::Ready;
        program.send(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        let again = self.log_level.iter().chain(self.subscriptions.values());
        for (at, text) in again.enumerate() {
            // Asked again under the relay's own id: the agent has its answer.
            if let Ok(mut question) = serde_json::from_slice::<Value>(text) {
                question["id"] = json!(format!("{OWN_ID}again-{at}"));
                program.send(question.to_string().as_bytes());
            }
        }
        let offered: Vec<&'static str> = LISTS
            .iter()
            .filter(|list| program.lists.offers(list.capability))
            .map(|list| list.method)
            .collect();
        ask_lists(program, &offered);
        self.last_used = Instant::now();
        for message in std::mem::take(&mut self.waiting) {
            self.pass_to_ready_program(message);
        }
        self.lists_read();
    }

    /// One page of a list the relay asked for.
    fn on_own_list(&mut self, list: &'static str, message: &Message) {
        let Some(program) = self.program.as_mut() else {
            return;
        };
        match program.lists.add_page(list, &message.text) {
            Some(cursor) => program.send(
                own_question(list, json!({ "cursor": cursor }))
                    .to_string()
                    .as_bytes(),
            ),
            None => {
                program.asked.remove(list);
                self.lists_read();
            }
        }
    }

    /// When every list is in: saves them, and tells the agent about the ones it has differently.
    fn lists_read(&mut self) {
        let Some(program) = self
            .program
            .as_ref()
            .filter(|program| program.phase == Phase::Ready && program.asked.is_empty())
        else {
            return;
        };
        if let Some(file) = &self.file {
            if let Err(reason) = file.save(&program.lists, &self.options) {
                eprintln!(
                    "{}: its tools were not saved, so it starts with every chat: {reason}",
                    self.options.name
                );
            }
        }
        let mut told = HashSet::new();
        for list in &LISTS {
            let now = program.lists.fingerprint(list.method);
            if now.is_none()
                || self
                    .given
                    .get(list.method)
                    .is_none_or(|had| Some(*had) == now)
            {
                continue;
            }
            // Until the agent asks again it has the old one, and one notice is enough for that.
            self.given.remove(list.method);
            if told.insert(list.changed) {
                self.out
                    .send(&json!({ "jsonrpc": "2.0", "method": list.changed }));
            }
        }
    }

    fn on_program_closed(&mut self) -> bool {
        let Some(program) = self.program.take() else {
            return true;
        };
        let phase = program.phase;
        let how = how_it_ended(program.real.end(&self.stopping));
        self.forget_questions();
        if phase == Phase::Starting {
            return self.start_failed(&how);
        }
        let text = format!("{} stopped while it worked: {how}.", self.options.name);
        for id in std::mem::take(&mut self.open).into_keys() {
            if let Ok(id) = serde_json::from_str::<Value>(&id) {
                self.refuse(&id, -32000, &text);
            }
        }
        if !self.waiting.is_empty() {
            return self.start_program();
        }
        true
    }

    fn stop_program(&mut self) {
        self.open.clear();
        if let Some(program) = self.program.take() {
            program.real.end(&self.stopping);
            self.forget_questions();
        }
    }

    /// Nobody waits for the answers any more once the program that asked is gone.
    fn forget_questions(&mut self) {
        for (ours, _) in self.asked_agent.drain() {
            self.out.send(&json!({
                "jsonrpc": "2.0",
                "method": "notifications/cancelled",
                "params": { "requestId": ours, "reason": "The connector's program ended." },
            }));
        }
    }
}

fn own_question(method: &str, params: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": format!("{OWN_ID}{method}"),
        "method": method,
        "params": params,
    })
}

fn ask_lists(program: &mut Program, lists: &[&'static str]) {
    for list in lists {
        if program.asked.insert(list) {
            program.lists.forget(list);
            program.send(own_question(list, json!({})).to_string().as_bytes());
        }
    }
}

/// The connector's own `initialize` answer, which also promises the notice the relay sends when a
/// saved list turns out to be old.
fn announced(mut result: Value) -> Value {
    if let Some(offers) = result
        .get_mut("capabilities")
        .and_then(Value::as_object_mut)
    {
        for (name, offer) in offers.iter_mut() {
            if matches!(name.as_str(), "tools" | "prompts" | "resources") && offer.is_object() {
                offer["listChanged"] = json!(true);
            }
        }
    }
    result
}
