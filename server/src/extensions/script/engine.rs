//! One script extension's QuickJS engine, on a thread of its own: it loads the extension's `main`
//! file, runs its handlers and renders, and hands what needs gxserver (ai.quick, session reads,
//! slot refreshes) back through [`Outgoing`].
//!
//! CDXC:Extensions 2026-12-09 WHY:
//! The contract's limits (docs/2026-12-09/chat-extensions/CONTRACT.md): 32 MB of memory, a render answers within 50 ms, a handler within 30 s, and an engine that keeps failing is switched off with a reason. QuickJS's interrupt handler enforces the time limits on code that never yields (a loop that never ends); a handler waiting on its promise is answered with a time-out by the loop below. Five failures in a row (a time limit, a render that throws) switch it off; a handler that throws is an answer (its message becomes a toast), not a failure.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, Instant},
};

use rquickjs::{CaughtError, Context, Ctx, Function, Object, Runtime};
use serde_json::{json, Value};

use super::logs::LogRing;
use super::manifest::MAX_SCRIPT_FILE_BYTES;

pub(crate) const MEMORY_LIMIT: usize = 32 * 1024 * 1024;
pub(crate) const RENDER_LIMIT: Duration = Duration::from_millis(50);
pub(crate) const HANDLER_LIMIT: Duration = Duration::from_secs(30);
/// Loading the extension (its module code and its setup function).
const LOAD_LIMIT: Duration = Duration::from_secs(5);
/// Failures in a row that switch an engine off.
const STRIKES_TO_STOP: u32 = 5;
const PRELUDE: &str = include_str!("prelude.js");
/// One storage value, and the whole of an extension's storage.
const STORAGE_VALUE_MAX_BYTES: usize = 256 * 1024;
const STORAGE_TOTAL_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Where `ctx.storage` keeps its values.
#[derive(Clone)]
pub(crate) enum Storage {
    /// The extension's `storage` in the extensions store (an installed extension).
    Store(super::super::ExtensionRegistry),
    /// In memory for this run (`ghostex extensions dev`).
    Memory(Arc<Mutex<BTreeMap<String, Value>>>),
}

impl Storage {
    fn get(&self, id: &str, key: &str) -> Result<Value, String> {
        match self {
            Self::Store(registry) => Ok(super::super::read_store(&registry.store_file)
                .map_err(|error| error.message)?
                .get(id)
                .and_then(|entry| entry.storage.get(key).cloned())
                .unwrap_or(Value::Null)),
            Self::Memory(map) => Ok(map
                .lock()
                .map_err(|_| "Storage is unavailable.".to_string())?
                .get(key)
                .cloned()
                .unwrap_or(Value::Null)),
        }
    }

    fn set(&self, id: &str, key: &str, value: Value) -> Result<(), String> {
        if key.trim().is_empty() || key.len() > 128 {
            return Err("Storage keys are 1 to 128 characters.".into());
        }
        if value.to_string().len() > STORAGE_VALUE_MAX_BYTES {
            return Err(format!(
                "A storage value is at most {STORAGE_VALUE_MAX_BYTES} bytes."
            ));
        }
        let apply = |storage: &mut BTreeMap<String, Value>| -> Result<(), String> {
            if value.is_null() {
                storage.remove(key);
            } else {
                storage.insert(key.to_string(), value.clone());
            }
            if serde_json::to_string(storage).map_or(0, |text| text.len()) > STORAGE_TOTAL_MAX_BYTES
            {
                return Err(format!(
                    "This extension's storage is full ({STORAGE_TOTAL_MAX_BYTES} bytes)."
                ));
            }
            Ok(())
        };
        match self {
            Self::Store(registry) => {
                let _guard = registry.lock().map_err(|error| error.message)?;
                let mut store = super::super::read_store(&registry.store_file)
                    .map_err(|error| error.message)?;
                let entry = store
                    .get_mut(id)
                    .ok_or_else(|| "The extension isn't installed.".to_string())?;
                apply(&mut entry.storage)?;
                super::super::write_store(&registry.store_file, &store)
                    .map_err(|error| error.message)
            }
            Self::Memory(map) => apply(
                &mut *map
                    .lock()
                    .map_err(|_| "Storage is unavailable.".to_string())?,
            ),
        }
    }
}

pub(crate) struct EngineSpec {
    pub(crate) id: String,
    /// The extension's folder, canonical.
    pub(crate) root: PathBuf,
    pub(crate) main: String,
    pub(crate) actions: Vec<String>,
    pub(crate) slots: Vec<String>,
    pub(crate) logs: LogRing,
    pub(crate) outgoing: tokio::sync::mpsc::UnboundedSender<Outgoing>,
    pub(crate) storage: Storage,
    pub(crate) generation: u64,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum InvokeKind {
    Action,
    Slot,
}

pub(crate) enum Command {
    Invoke {
        kind: InvokeKind,
        id: String,
        event: Value,
        data: Value,
        reply: tokio::sync::oneshot::Sender<CallOutcome>,
    },
    Render {
        slot: String,
        session: String,
        reply: mpsc::Sender<RenderOutcome>,
    },
    Emit {
        name: &'static str,
        payload: Value,
    },
    Resolve {
        id: u64,
        result: Result<Value, String>,
    },
    Stop,
}

#[derive(Debug)]
pub(crate) enum CallOutcome {
    Done {
        ok: bool,
        effects: Vec<Value>,
        message: Option<String>,
    },
    TimedOut,
    Failed(String),
}

#[derive(Clone, Debug)]
pub(crate) struct SlotRender {
    pub(crate) html: String,
    pub(crate) height: Option<u32>,
}

#[derive(Clone, Debug)]
pub(crate) enum RenderOutcome {
    /// `None`: no slot for this session.
    Ready(Option<SlotRender>),
    /// `render` returned a promise that hasn't settled yet; its answer comes as
    /// [`Outgoing::Rendered`].
    Pending,
    /// Already logged by the engine; the slot keeps what it showed.
    Failed(#[allow(dead_code)] String),
}

/// What an engine asks of gxserver.
pub(crate) enum Outgoing {
    Request {
        extension: String,
        generation: u64,
        id: u64,
        kind: String,
        payload: Value,
    },
    Refresh {
        extension: String,
        generation: u64,
        session: Option<String>,
    },
    Rendered {
        extension: String,
        generation: u64,
        slot: String,
        session: String,
        outcome: RenderOutcome,
    },
    /// The engine switched itself off after failing again and again.
    Stopped {
        extension: String,
        generation: u64,
        reason: String,
    },
}

#[derive(Clone)]
pub(crate) struct EngineHandle {
    pub(crate) tx: mpsc::Sender<Command>,
    pub(crate) generation: u64,
}

impl EngineHandle {
    pub(crate) fn send(&self, command: Command) -> bool {
        self.tx.send(command).is_ok()
    }

    pub(crate) fn stop(&self) {
        let _ = self.tx.send(Command::Stop);
    }
}

/// Starts the engine and waits until its extension loaded: an error is the reason it could not.
pub(crate) fn spawn(spec: EngineSpec) -> Result<EngineHandle, String> {
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::channel();
    let generation = spec.generation;
    std::thread::Builder::new()
        .name(format!("ext-script-{}", spec.id))
        .stack_size(8 * 1024 * 1024)
        .spawn(move || run(spec, rx, ready_tx))
        .map_err(|error| format!("Could not start its engine: {error}"))?;
    match ready_rx.recv_timeout(LOAD_LIMIT + Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(EngineHandle { tx, generation }),
        Ok(Err(error)) => Err(error),
        Err(_) => {
            let _ = tx.send(Command::Stop);
            Err("It took too long to start.".to_string())
        }
    }
}

/// What the natives collect while JavaScript runs, read after every call into it.
#[derive(Default)]
struct Mailbox {
    done: RefCell<Vec<(u64, String)>>,
    posts: RefCell<Vec<String>>,
}

struct PendingCall {
    reply: tokio::sync::oneshot::Sender<CallOutcome>,
    deadline: Instant,
}

struct Engine {
    spec: EngineSpec,
    context: Context,
    deadline: Rc<Cell<Option<Instant>>>,
    interrupted: Rc<Cell<bool>>,
    mailbox: Rc<Mailbox>,
    calls: HashMap<u64, PendingCall>,
    next_call: u64,
    next_render: u64,
    /// Failures in a row of renders, and of handlers (and event handlers and promise callbacks),
    /// counted apart so a handler that works never hides a render that keeps failing.
    render_strikes: u32,
    call_strikes: u32,
}

fn run(spec: EngineSpec, rx: mpsc::Receiver<Command>, ready: mpsc::Sender<Result<(), String>>) {
    let mut engine = match Engine::new(spec) {
        Ok(engine) => engine,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    loop {
        let wait = engine
            .calls
            .values()
            .map(|call| call.deadline.saturating_duration_since(Instant::now()))
            .min()
            .unwrap_or(Duration::from_secs(3600));
        match rx.recv_timeout(wait) {
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Ok(command) => engine.handle(command),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        engine.expire_calls();
        if engine.render_strikes.max(engine.call_strikes) >= STRIKES_TO_STOP {
            let reason = format!(
                "It was switched off after failing {STRIKES_TO_STOP} times in a row (a handler or a render took too long or threw)."
            );
            engine.log("error", &reason);
            let _ = engine.spec.outgoing.send(Outgoing::Stopped {
                extension: engine.spec.id.clone(),
                generation: engine.spec.generation,
                reason,
            });
            break;
        }
    }
    for (_, call) in engine.calls.drain() {
        let _ = call
            .reply
            .send(CallOutcome::Failed("The extension stopped.".to_string()));
    }
}

/// `dir` (relative to the folder) and a `require` name → the file it means, inside the folder.
fn resolve_module(root: &Path, dir: &str, request: &str) -> Result<Value, String> {
    if request.is_empty() || Path::new(request).is_absolute() {
        return Err(format!(
            "Cannot require {request:?}: only \"ghostex\" and files inside the extension's folder."
        ));
    }
    if !(request.starts_with("./") || request.starts_with("../")) {
        return Err(format!(
            "Cannot require {request:?}: only \"ghostex\" and relative files (\"./file.js\") are available."
        ));
    }
    let base = root.join(dir).join(request);
    let candidates = [
        base.clone(),
        base.with_extension("js"),
        PathBuf::from(format!("{}.js", base.display())),
        PathBuf::from(format!("{}.json", base.display())),
        base.join("index.js"),
    ];
    for candidate in candidates {
        let Ok(path) = std::fs::canonicalize(&candidate) else {
            continue;
        };
        if !path.starts_with(root) {
            return Err(format!(
                "Cannot require {request:?}: it is outside the extension's folder."
            ));
        }
        let Ok(metadata) = std::fs::metadata(&path) else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        if metadata.len() > MAX_SCRIPT_FILE_BYTES {
            return Err(format!(
                "Cannot require {request:?}: it is over {MAX_SCRIPT_FILE_BYTES} bytes."
            ));
        }
        let source = std::fs::read_to_string(&path)
            .map_err(|error| format!("Cannot read {request:?}: {error}"))?;
        let relative = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let parent = Path::new(&relative)
            .parent()
            .map(|parent| parent.to_string_lossy().to_string())
            .unwrap_or_default();
        return Ok(json!({
            "path": relative,
            "dir": parent,
            "json": relative.to_ascii_lowercase().ends_with(".json"),
            "source": source,
        }));
    }
    Err(format!("Cannot find module {request:?}."))
}

impl Engine {
    fn new(spec: EngineSpec) -> Result<Self, String> {
        let runtime =
            Runtime::new().map_err(|error| format!("Could not start QuickJS: {error}"))?;
        runtime.set_memory_limit(MEMORY_LIMIT);
        runtime.set_max_stack_size(1024 * 1024);
        let deadline: Rc<Cell<Option<Instant>>> = Rc::default();
        let interrupted: Rc<Cell<bool>> = Rc::default();
        {
            let deadline = deadline.clone();
            let interrupted = interrupted.clone();
            runtime.set_interrupt_handler(Some(Box::new(move || {
                let over = deadline.get().is_some_and(|at| Instant::now() >= at);
                if over {
                    interrupted.set(true);
                }
                over
            })));
        }
        let context =
            Context::full(&runtime).map_err(|error| format!("Could not start QuickJS: {error}"))?;
        let mailbox: Rc<Mailbox> = Rc::default();
        let mut engine = Self {
            spec,
            context,
            deadline,
            interrupted,
            mailbox,
            calls: HashMap::new(),
            next_call: 1,
            next_render: 1,
            render_strikes: 0,
            call_strikes: 0,
        };
        engine.install()?;
        engine.load()?;
        Ok(engine)
    }

    fn log(&self, level: &str, text: &str) {
        self.spec.logs.push(&self.spec.id, level, text);
    }

    /// The natives the prelude takes for itself, then the prelude.
    fn install(&mut self) -> Result<(), String> {
        let id = self.spec.id.clone();
        let logs = self.spec.logs.clone();
        let root = self.spec.root.clone();
        let mailbox = self.mailbox.clone();
        let outgoing = self.spec.outgoing.clone();
        let generation = self.spec.generation;
        let storage = self.spec.storage.clone();
        self.context.with(|ctx| -> Result<(), String> {
            let fail = |error: rquickjs::Error| format!("Could not set up QuickJS: {error}");
            let globals = ctx.globals();
            {
                let (id, logs) = (id.clone(), logs.clone());
                globals
                    .set(
                        "__gx_log",
                        Function::new(ctx.clone(), move |level: String, text: String| {
                            logs.push(&id, &level, &text);
                        })
                        .map_err(fail)?,
                    )
                    .map_err(fail)?;
            }
            globals
                .set(
                    "__gx_read",
                    Function::new(ctx.clone(), move |dir: String, request: String| -> String {
                        match resolve_module(&root, &dir, &request) {
                            Ok(found) => found.to_string(),
                            Err(error) => json!({ "error": error }).to_string(),
                        }
                    })
                    .map_err(fail)?,
                )
                .map_err(fail)?;
            {
                let mailbox = mailbox.clone();
                globals
                    .set(
                        "__gx_done",
                        Function::new(ctx.clone(), move |call: f64, answer: String| {
                            mailbox.done.borrow_mut().push((call as u64, answer));
                        })
                        .map_err(fail)?,
                    )
                    .map_err(fail)?;
            }
            {
                let mailbox = mailbox.clone();
                globals
                    .set(
                        "__gx_post",
                        Function::new(ctx.clone(), move |message: String| {
                            mailbox.posts.borrow_mut().push(message);
                        })
                        .map_err(fail)?,
                    )
                    .map_err(fail)?;
            }
            {
                let id = id.clone();
                globals
                    .set(
                        "__gx_request",
                        Function::new(
                            ctx.clone(),
                            move |request: f64, kind: String, payload: String| {
                                let _ = outgoing.send(Outgoing::Request {
                                    extension: id.clone(),
                                    generation,
                                    id: request as u64,
                                    kind,
                                    payload: serde_json::from_str(&payload).unwrap_or(Value::Null),
                                });
                            },
                        )
                        .map_err(fail)?,
                    )
                    .map_err(fail)?;
            }
            {
                let (id, storage) = (id.clone(), storage.clone());
                globals
                    .set(
                        "__gx_storage_get",
                        Function::new(ctx.clone(), move |key: String| -> String {
                            match storage.get(&id, &key) {
                                Ok(value) => json!({ "value": value }).to_string(),
                                Err(error) => json!({ "error": error }).to_string(),
                            }
                        })
                        .map_err(fail)?,
                    )
                    .map_err(fail)?;
            }
            {
                let (id, storage) = (id.clone(), storage.clone());
                globals
                    .set(
                        "__gx_storage_set",
                        Function::new(ctx.clone(), move |key: String, value: String| -> String {
                            let value = serde_json::from_str(&value).unwrap_or(Value::Null);
                            storage.set(&id, &key, value).err().unwrap_or_default()
                        })
                        .map_err(fail)?,
                    )
                    .map_err(fail)?;
            }
            ctx.eval::<(), _>(PRELUDE)
                .map_err(|error| format!("Could not set up QuickJS: {}", caught(&ctx, error)))
        })
    }

    fn load(&mut self) -> Result<(), String> {
        let contributes = json!({ "actions": self.spec.actions, "slots": self.spec.slots });
        let main = self.spec.main.trim_start_matches("./").to_string();
        let answer = self.call_host(
            Instant::now() + LOAD_LIMIT,
            "load",
            (main, contributes.to_string()),
        );
        self.run_jobs(Instant::now() + LOAD_LIMIT);
        self.drain();
        match answer {
            Ok(message) if message.is_empty() => Ok(()),
            Ok(message) => Err(message),
            Err(HostError::TimedOut) => Err(format!(
                "Loading took longer than {} seconds.",
                LOAD_LIMIT.as_secs()
            )),
            Err(HostError::Threw(error)) => Err(error),
        }
    }

    /// Calls `__ghostexHost[name](...args)` under a time limit; it answers a string.
    fn call_host<A>(&mut self, deadline: Instant, name: &str, args: A) -> Result<String, HostError>
    where
        A: for<'js> rquickjs::function::IntoArgs<'js>,
    {
        self.interrupted.set(false);
        self.deadline.set(Some(deadline));
        let result = self.context.with(|ctx| -> Result<String, String> {
            let host: Object = ctx
                .globals()
                .get("__ghostexHost")
                .map_err(|error| caught(&ctx, error))?;
            let function: Function = host.get(name).map_err(|error| caught(&ctx, error))?;
            function
                .call::<_, rquickjs::Value>(args)
                .map(|value| {
                    value
                        .as_string()
                        .and_then(|text| text.to_string().ok())
                        .unwrap_or_default()
                })
                .map_err(|error| caught(&ctx, error))
        });
        self.deadline.set(None);
        match result {
            Ok(text) => Ok(text),
            Err(_) if self.interrupted.get() => Err(HostError::TimedOut),
            Err(error) => Err(HostError::Threw(error)),
        }
    }

    /// Runs the promise jobs that are ready, under a time limit.
    fn run_jobs(&mut self, deadline: Instant) {
        self.interrupted.set(false);
        self.deadline.set(Some(deadline));
        loop {
            // Stops at the first job that throws; the next round goes on with the rest.
            let drained = self.context.with(|ctx| {
                ctx.drain_jobs().map_err(|error| {
                    let thrown = error.into_value(&ctx).map(|value| ctx.throw(value));
                    caught(&ctx, thrown.unwrap_or_else(|error| error))
                })
            });
            match drained {
                Ok(()) => break,
                Err(message) => {
                    if self.interrupted.get() {
                        self.log("error", "A promise callback took too long and was stopped.");
                        self.call_strikes += 1;
                        break;
                    }
                    self.log(
                        "error",
                        &format!("Uncaught in a promise callback: {message}"),
                    );
                }
            }
        }
        self.deadline.set(None);
    }

    /// The deadline jobs run under: the nearest handler's, or a handler's limit from now.
    fn jobs_deadline(&self) -> Instant {
        self.calls
            .values()
            .map(|call| call.deadline)
            .min()
            .unwrap_or_else(|| Instant::now() + HANDLER_LIMIT)
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Invoke {
                kind,
                id,
                event,
                data,
                reply,
            } => {
                let call = self.next_call;
                self.next_call += 1;
                let deadline = Instant::now() + HANDLER_LIMIT;
                self.calls.insert(call, PendingCall { reply, deadline });
                let kind_name = match kind {
                    InvokeKind::Action => "action",
                    InvokeKind::Slot => "slot",
                };
                let outcome = self.call_host(
                    deadline,
                    "invoke",
                    (
                        call as f64,
                        kind_name.to_string(),
                        id,
                        event.to_string(),
                        data.to_string(),
                    ),
                );
                if let Err(error) = outcome {
                    self.fail_call(call, error);
                }
                let deadline = self.jobs_deadline();
                self.run_jobs(deadline);
                self.drain();
            }
            Command::Render {
                slot,
                session,
                reply,
            } => {
                let outcome = self.render(&slot, &session);
                let _ = reply.send(outcome);
            }
            Command::Emit { name, payload } => {
                let deadline = Instant::now() + HANDLER_LIMIT;
                if let Err(HostError::TimedOut) =
                    self.call_host(deadline, "emit", (name.to_string(), payload.to_string()))
                {
                    self.log(
                        "error",
                        &format!("A {name} handler took too long and was stopped."),
                    );
                    self.call_strikes += 1;
                }
                let deadline = self.jobs_deadline();
                self.run_jobs(deadline);
                self.drain();
            }
            Command::Resolve { id, result } => {
                let (ok, text) = match result {
                    Ok(value) => (true, value.to_string()),
                    Err(message) => (false, message),
                };
                let deadline = self.jobs_deadline();
                let _ = self.call_host(deadline, "resolve", (id as f64, ok, text));
                let deadline = self.jobs_deadline();
                self.run_jobs(deadline);
                self.drain();
            }
            Command::Stop => {}
        }
    }

    fn render(&mut self, slot: &str, session: &str) -> RenderOutcome {
        let seq = self.next_render;
        self.next_render += 1;
        let deadline = Instant::now() + RENDER_LIMIT;
        let answer = self.call_host(
            deadline,
            "render",
            (slot.to_string(), session.to_string(), seq as f64),
        );
        let answer = match answer {
            Ok(text) => serde_json::from_str::<Value>(&text).unwrap_or(Value::Null),
            Err(HostError::TimedOut) => {
                self.render_strikes += 1;
                let message = format!(
                    "Rendering slot {slot} took longer than {} ms.",
                    RENDER_LIMIT.as_millis()
                );
                self.log("error", &message);
                return RenderOutcome::Failed(message);
            }
            Err(HostError::Threw(error)) => {
                self.render_strikes += 1;
                self.log("error", &format!("Rendering slot {slot} failed: {error}"));
                return RenderOutcome::Failed(error);
            }
        };
        if answer.get("pending").and_then(Value::as_bool) == Some(true) {
            // An async render that settles within the render limit answers right away.
            self.run_jobs(deadline.max(Instant::now() + Duration::from_millis(5)));
            let settled = {
                let mut posts = self.mailbox.posts.borrow_mut();
                let position = posts.iter().position(|post| {
                    serde_json::from_str::<Value>(post).is_ok_and(|post| {
                        post["type"] == "rendered" && post["seq"].as_u64() == Some(seq)
                    })
                });
                position.map(|position| posts.remove(position))
            };
            self.drain();
            return match settled {
                Some(post) => {
                    let post = serde_json::from_str::<Value>(&post).unwrap_or(Value::Null);
                    self.render_outcome(slot, &post)
                }
                None => RenderOutcome::Pending,
            };
        }
        self.render_outcome(slot, &answer)
    }

    fn render_outcome(&mut self, slot: &str, answer: &Value) -> RenderOutcome {
        if let Some(error) = answer.get("error").and_then(Value::as_str) {
            self.render_strikes += 1;
            self.log("error", &format!("Rendering slot {slot} failed: {error}"));
            return RenderOutcome::Failed(error.to_string());
        }
        self.render_strikes = 0;
        match answer.get("result") {
            Some(Value::Object(result)) => RenderOutcome::Ready(Some(SlotRender {
                html: result
                    .get("html")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                height: result
                    .get("height")
                    .and_then(Value::as_f64)
                    .map(|height| height.round().clamp(0.0, 10_000.0) as u32),
            })),
            _ => RenderOutcome::Ready(None),
        }
    }

    fn fail_call(&mut self, call: u64, error: HostError) {
        let Some(pending) = self.calls.remove(&call) else {
            return;
        };
        let outcome = match error {
            HostError::TimedOut => {
                self.call_strikes += 1;
                self.log(
                    "error",
                    "A handler took longer than 30 seconds and was stopped.",
                );
                CallOutcome::TimedOut
            }
            HostError::Threw(error) => {
                self.log("error", &format!("A handler failed: {error}"));
                CallOutcome::Failed(error)
            }
        };
        let _ = pending.reply.send(outcome);
    }

    /// Answers the calls whose handlers finished, and passes on what the code posted.
    fn drain(&mut self) {
        let done = std::mem::take(&mut *self.mailbox.done.borrow_mut());
        for (call, answer) in done {
            let Some(pending) = self.calls.remove(&call) else {
                continue;
            };
            let answer = serde_json::from_str::<Value>(&answer).unwrap_or(Value::Null);
            self.call_strikes = 0;
            let _ = pending.reply.send(CallOutcome::Done {
                ok: answer["ok"].as_bool() == Some(true),
                effects: answer["effects"].as_array().cloned().unwrap_or_default(),
                message: answer["message"].as_str().map(str::to_string),
            });
        }
        let posts = std::mem::take(&mut *self.mailbox.posts.borrow_mut());
        for post in posts {
            let post = serde_json::from_str::<Value>(&post).unwrap_or(Value::Null);
            let (extension, generation) = (self.spec.id.clone(), self.spec.generation);
            match post["type"].as_str() {
                Some("refresh") => {
                    let _ = self.spec.outgoing.send(Outgoing::Refresh {
                        extension,
                        generation,
                        session: post["session"].as_str().map(str::to_string),
                    });
                }
                Some("rendered") => {
                    let slot = post["slot"].as_str().unwrap_or_default().to_string();
                    let session = post["session"].as_str().unwrap_or_default().to_string();
                    let outcome = self.render_outcome(&slot, &post);
                    let _ = self.spec.outgoing.send(Outgoing::Rendered {
                        extension,
                        generation,
                        slot,
                        session,
                        outcome,
                    });
                }
                _ => {}
            }
        }
    }

    /// Handlers still waiting past their 30 seconds are answered with a time-out.
    fn expire_calls(&mut self) {
        let now = Instant::now();
        let expired: Vec<u64> = self
            .calls
            .iter()
            .filter(|(_, call)| call.deadline <= now)
            .map(|(id, _)| *id)
            .collect();
        for call in expired {
            self.fail_call(call, HostError::TimedOut);
        }
    }
}

enum HostError {
    TimedOut,
    Threw(String),
}

fn caught(ctx: &Ctx<'_>, error: rquickjs::Error) -> String {
    CaughtError::from_error(ctx, error).to_string()
}
