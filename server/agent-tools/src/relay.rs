//! One of the user's own connectors in one chat, started only when the chat uses it. It stands in
//! the connector's place under the connector's name, answers what an agent asks at its start from
//! a saved copy (relay_lists.rs), starts the real program with the first call, hands everything on
//! untouched, and stops the program after a while without a call.
//!
//! CDXC:Connectors 2026-12-28 DECISION:
//! User (Q3443, "build", in t3code's shape): "Start connectors only when used" is a switch, off by default, that puts this relay in the place of the connectors in an agent's own settings. Every chat keeps a program of its own; one is never shared between chats. A connector can be set to start with every chat instead.
//!
//! CDXC:Connectors 2026-12-28 WHY:
//! The agent can't wait for the program at its start (that is the memory this saves), so what it asks then comes from the last time the program ran. The saved copy is per agent and protocol version, because a connector may answer Claude and Codex differently, and Codex refuses a version it did not ask for. `server/discover`, the newer protocol's first question, is refused like a connector that doesn't know it would: both Claude Code 2.1.358 and Codex 0.180.0 then ask the older `initialize`, which every connector answers.
//! Messages are passed on as the bytes they came in: a screenshot is megabytes, and rebuilding a tool's schema would put its fields in another order than the model gets without the relay.
//! SEE-ALSO: server/src/connectors/agent/when_used.rs (who puts it in a chat, and reads what to start).

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{json, Value};

use crate::relay_lists::{self, Lists, ListsFile, LISTS};
use crate::stdio::McpStdio;

/// How long a program stays after its last call.
pub const IDLE: Duration = Duration::from_secs(10 * 60);
/// `npx` and `uvx` may download the program first.
const START_LIMIT: Duration = Duration::from_secs(120);
/// How long a program that was told to stop may take to end by itself.
const STOP_WAIT: Duration = Duration::from_secs(3);
/// The same when the chat itself is ending: Claude and Codex end their connectors within seconds.
const QUICK_STOP_WAIT: Duration = Duration::from_millis(500);
/// The ids of the relay's own questions to the program.
const OWN_ID: &str = "ghostex-relay:";
const INITIALIZE: &str = "initialize";
/// The end of the program's error output, kept to say why it did not start.
const ERROR_LINES: usize = 5;
const ERROR_CHARS: usize = 600;

/// What to stand in for.
pub struct Options {
    /// The connector's name in the agent's settings.
    pub name: String,
    /// The folder of saved lists.
    pub lists: PathBuf,
    pub idle: Duration,
    /// The variables the connector's own settings give it, by name; the values are in this
    /// process's environment already.
    pub env_names: Vec<String>,
    pub command: String,
    pub args: Vec<String>,
}

impl Options {
    /// `--name <name> --lists <folder> [--idle-seconds <n>] [--env <NAME>]… -- <command> [args…]`.
    pub fn parse(words: &[String]) -> Option<Options> {
        let mut options = Options {
            name: String::new(),
            lists: PathBuf::new(),
            idle: IDLE,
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
                "--idle-seconds" => {
                    options.idle = Duration::from_secs(words.next()?.parse().ok()?);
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
        ];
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
    child: Child,
    stdin: Option<ChildStdin>,
    errors: Arc<Mutex<VecDeque<String>>>,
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
    fn send(&mut self, text: &[u8]) {
        let Some(stdin) = self.stdin.as_mut() else {
            return;
        };
        let line = text.trim_ascii();
        // One message is one line, whatever framing the agent sent it in.
        let sent = if line.contains(&b'\n') {
            match serde_json::from_slice::<Value>(line) {
                Ok(value) => writeln!(stdin, "{value}"),
                Err(_) => return,
            }
        } else {
            stdin.write_all(line).and_then(|()| stdin.write_all(b"\n"))
        };
        // A program that is gone says so by closing its output.
        let _ = sent.and_then(|()| stdin.flush());
    }

    fn last_errors(&self) -> String {
        let lines = self.errors.lock().unwrap_or_else(PoisonError::into_inner);
        let text = lines.iter().cloned().collect::<Vec<_>>().join("\n");
        let skip = text.chars().count().saturating_sub(ERROR_CHARS);
        text.chars().skip(skip).collect()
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
    last_used: Instant,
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
        last_used: Instant::now(),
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
    // any other thread starts, leaves them to the thread that waits for them. A started program
    // gets an empty mask back from `Command`.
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
        while unsafe { libc::sigwait(&signals, &mut signal) } == 0 {
            stopping.store(true, Ordering::Relaxed);
            let _ = events.send(Event::Stop);
        }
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
                Some(Event::ClientClosed | Event::Stop) | None => return true,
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
            Phase::Starting => Some(program.started + START_LIMIT),
            Phase::Answered => None,
            Phase::Ready if !program.asked.is_empty() => Some(program.started + START_LIMIT),
            Phase::Ready => (self.open.is_empty() && self.subscriptions.is_empty())
                .then(|| self.last_used + self.options.idle),
        }
    }

    fn on_deadline(&mut self) -> bool {
        if self
            .program
            .as_ref()
            .is_some_and(|program| program.phase == Phase::Starting)
        {
            self.stop_program();
            return self.start_failed("it did not answer within two minutes");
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
            // The agent's answer to a question of the program's.
            if let Some(program) = self.program.as_mut() {
                program.send(&message.text);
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
                    if let Some(program) = self.program.as_mut() {
                        program.send(&message.text);
                    }
                }
            }
            _ => {
                if let Some(program) = self
                    .program
                    .as_mut()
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
        let saved = file.read();
        self.file = Some(file);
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
        let number = self.programs;
        let mut command = Command::new(program_path(&self.options.command));
        command
            .args(&self.options.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        in_its_own_group(&mut command);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) => {
                let line = format!("{}: {error}", self.options.command);
                return self.start_failed(&line);
            }
        };
        let errors = Arc::new(Mutex::new(VecDeque::new()));
        let errors_done = child.stderr.take().map(|stderr| {
            let errors = Arc::clone(&errors);
            std::thread::spawn(move || keep_errors(stderr, &errors))
        });
        if let Some(stdout) = child.stdout.take() {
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
                // Its last words come over another pipe, which a program it started may hold open.
                let wait = Instant::now() + Duration::from_millis(500);
                while errors_done.as_ref().is_some_and(|done| !done.is_finished())
                    && Instant::now() < wait
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                let _ = events.send(Event::ProgramClosed(number));
            });
        }
        let mut program = Program {
            number,
            stdin: child.stdin.take(),
            child,
            errors,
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
        let text = relay_lists::without_secrets(
            &format!("{} did not start: {}", self.options.name, reason.trim()),
            &self.options,
        );
        self.program = None;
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

    fn on_program(&mut self, message: Message) -> bool {
        if message.head.method.is_some() {
            if message.head.id.is_none() {
                self.on_program_notice(&message);
            }
            self.out.send_text(&message.text);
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

    fn on_program_notice(&mut self, message: &Message) {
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
    }

    /// The program answered `initialize`.
    fn on_started(&mut self, message: &Message) -> bool {
        let answer = message.value();
        let Some(result) = answer.get("result").filter(|result| result.is_object()) else {
            let reason = answer["error"]["message"]
                .as_str()
                .unwrap_or("it refused to start")
                .to_string();
            self.stop_program();
            return self.start_failed(&reason);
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
        let errors = program.last_errors();
        let phase = program.phase;
        end(program, &self.stopping);
        if phase == Phase::Starting {
            return self.start_failed(if errors.trim().is_empty() {
                "it ended without saying why"
            } else {
                &errors
            });
        }
        let text = relay_lists::without_secrets(
            format!("{} stopped while it worked. {errors}", self.options.name).trim(),
            &self.options,
        );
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
            end(program, &self.stopping);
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

fn keep_errors(stderr: impl Read, errors: &Mutex<VecDeque<String>>) {
    let mut stderr = BufReader::new(stderr);
    let mut line = Vec::new();
    while matches!(stderr.read_until(b'\n', &mut line), Ok(read) if read > 0) {
        let text = String::from_utf8_lossy(&line).trim_end().to_string();
        line.clear();
        // The agent keeps what its connectors write there.
        eprintln!("{text}");
        if text.trim().is_empty() {
            continue;
        }
        let mut errors = errors.lock().unwrap_or_else(PoisonError::into_inner);
        if errors.len() == ERROR_LINES {
            errors.pop_front();
        }
        errors.push_back(text);
    }
}

/// A group of its own, so that what the program started (`npx` starts Node) ends with it, and on
/// Linux an end with the relay, however that ends. Elsewhere its closed input tells it.
#[cfg(unix)]
fn in_its_own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
    #[cfg(target_os = "linux")]
    // SAFETY: `prctl` is async-signal-safe. The signal comes when the thread that started the
    // program ends, which is the relay's main one.
    unsafe {
        command.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
            Ok(())
        });
    }
}

#[cfg(windows)]
fn in_its_own_group(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

/// Closing its input is how a connector is asked to stop; one that doesn't is ended.
fn end(mut program: Program, stopping: &AtomicBool) {
    drop(program.stdin.take());
    let mut asked = Instant::now();
    let mut told = false;
    loop {
        if matches!(program.child.try_wait(), Ok(Some(_)) | Err(_)) {
            // What it started and left behind.
            signal_group(&mut program.child, true);
            return;
        }
        let wait = if stopping.load(Ordering::Relaxed) {
            QUICK_STOP_WAIT
        } else {
            STOP_WAIT
        };
        if asked.elapsed() >= wait {
            signal_group(&mut program.child, told);
            if told {
                let _ = program.child.wait();
                return;
            }
            told = true;
            asked = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(unix)]
fn signal_group(child: &mut Child, now: bool) {
    let signal = if now { libc::SIGKILL } else { libc::SIGTERM };
    // SAFETY: the group was made for this child, and its id stays taken while anyone is in it.
    unsafe {
        libc::kill(-(child.id() as i32), signal);
    }
}

#[cfg(windows)]
fn signal_group(child: &mut Child, _now: bool) {
    if matches!(child.try_wait(), Ok(None)) {
        // With what it started: `npx` runs through `cmd`.
        let _ = Command::new("taskkill")
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        let _ = child.kill();
    }
}

#[cfg(unix)]
fn program_path(command: &str) -> PathBuf {
    PathBuf::from(command)
}

/// `npx` is `npx.cmd` on Windows, which only a shell finds by its short name.
#[cfg(windows)]
fn program_path(command: &str) -> PathBuf {
    let plain = PathBuf::from(command);
    if plain.extension().is_some() || plain.components().count() > 1 {
        return plain;
    }
    let endings = std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT".to_string());
    std::env::var_os("PATH")
        .iter()
        .flat_map(std::env::split_paths)
        .flat_map(|folder| {
            endings
                .split(';')
                .map(|ending| folder.join(format!("{command}{ending}")))
                .collect::<Vec<_>>()
        })
        .find(|path| path.is_file())
        .unwrap_or(plain)
}
