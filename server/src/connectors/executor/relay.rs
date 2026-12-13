//! The one `executor mcp` this gxserver runs for its agents: the CLI's stdio relay to the signed-in
//! host's MCP endpoint, which renews the sign-in itself. Ghostex speaks JSON-RPC to it over its
//! stdin and stdout, several requests at once, and stops it after 15 minutes unused, when the
//! sign-in changes and when gxserver exits.
//!
//! CDXC:Connectors 2026-12-11 DECISION:
//! User (Executor CLI page): agents reach the Executor CLI only through Ghostex, as the `executor_*` tools of `ghostex-connectors`, so Ghostex's cards and Ask / Allow / Never rules keep answering Executor's approvals; agents are not given `executor mcp` themselves. User (Connectors Hub plan, P1, the #1508 fix): a "This computer" choice for a Local Executor ("it has no sign-in; this overrides the 2026-11-27 'no Executor tools until the CLI is signed in' rule only when the user picks Local on purpose"). So the relay names the signed-in host (`--host`) when the CLI is signed in, and is started without a host, which reaches the CLI's local background Executor, only when the user picked This computer (local.rs). Supersedes the 2026-11-27 decision that agents get nothing until the CLI is signed in, for that choice only.

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::cli;

const IDLE_STOP_AFTER: Duration = Duration::from_secs(15 * 60);
const IDLE_CHECK_EVERY: Duration = Duration::from_secs(60);
const INITIALIZE_WITHIN: Duration = Duration::from_secs(60);
const PROTOCOL_VERSION: &str = "2025-06-18";
/// The relay's last stderr lines kept for an error message.
const STDERR_LINES: usize = 3;

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Relay {
    /// The signed-in host it names; `None` for This computer.
    host: Option<String>,
    _local_client: Option<tempfile::TempDir>,
    child: Mutex<Child>,
    /// Set by the first `stop`, which signals the process group while its leader is not yet
    /// reaped; later calls signal nothing, as the pid may belong to another process by then.
    stopped: AtomicBool,
    stdin: Mutex<ChildStdin>,
    pending: Arc<Mutex<HashMap<u64, mpsc::Sender<Value>>>>,
    next_id: AtomicU64,
    alive: Arc<AtomicBool>,
    last_used: Mutex<Instant>,
    stderr: Arc<Mutex<VecDeque<String>>>,
}

static RELAY: Mutex<Option<Arc<Relay>>> = Mutex::new(None);

/// Why a request through the relay failed.
enum Failure {
    /// It never reached the relay (writing to it failed), so it can be sent again.
    NotSent(String),
    /// The relay stopped after it took the request: it may have run.
    Lost(String),
    /// Executor answered with an error, or didn't answer in time.
    Other(String),
}

impl Failure {
    fn message(self) -> String {
        match self {
            Failure::NotSent(text) | Failure::Lost(text) | Failure::Other(text) => text,
        }
    }
}
static START: Mutex<()> = Mutex::new(());

impl Relay {
    fn write(&self, message: &Value) -> Result<(), String> {
        let mut stdin = lock(&self.stdin);
        writeln!(stdin, "{message}")
            .and_then(|_| stdin.flush())
            .map_err(|_| self.gone())
    }

    fn gone(&self) -> String {
        let tail: Vec<String> = lock(&self.stderr).iter().cloned().collect();
        if tail.is_empty() {
            "The Executor CLI's MCP relay stopped.".to_string()
        } else {
            format!("The Executor CLI's MCP relay stopped: {}", tail.join(" | "))
        }
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, Failure> {
        *lock(&self.last_used) = Instant::now();
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, answer) = mpsc::channel();
        lock(&self.pending).insert(id, sender);
        let sent = self
            .write(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .map_err(Failure::NotSent);
        let reply = sent.and_then(|_| {
            answer.recv_timeout(timeout).map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => Failure::Other(format!(
                    "Executor didn't answer within {} seconds.",
                    timeout.as_secs()
                )),
                mpsc::RecvTimeoutError::Disconnected => Failure::Lost(self.gone()),
            })
        });
        lock(&self.pending).remove(&id);
        *lock(&self.last_used) = Instant::now();
        let reply = reply?;
        if let Some(error) = reply.get("error") {
            return Err(Failure::Other(
                error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Executor refused the request.")
                    .to_string(),
            ));
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    fn stop(&self) {
        self.alive.store(false, Ordering::Relaxed);
        if self.stopped.swap(true, Ordering::Relaxed) {
            return;
        }
        let mut child = lock(&self.child);
        #[cfg(unix)]
        // SAFETY: signals the relay's own process group, which `start` created for it.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGTERM);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        #[cfg(unix)]
        // SAFETY: as above.
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Answers a request the relay sends Ghostex: `ping`, and a refusal for anything else (Ghostex
/// offers no roots, sampling or elicitation; in model mode approvals come back as results).
fn answer_server_request(relay_stdin: &Mutex<ChildStdin>, message: &Value) {
    let Some(id) = message.get("id").cloned() else {
        return;
    };
    let reply = if message.get("method").and_then(Value::as_str) == Some("ping") {
        json!({ "jsonrpc": "2.0", "id": id, "result": {} })
    } else {
        json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "Not supported by Ghostex" } })
    };
    let mut stdin = lock(relay_stdin);
    let _ = writeln!(stdin, "{reply}").and_then(|_| stdin.flush());
}

fn start(executable: &Path, host: Option<&str>) -> Result<Arc<Relay>, String> {
    let mut command = cli::command(executable, host);
    let local_client = if host.is_none() {
        Some(super::local::isolate(&mut command)?)
    } else {
        None
    };
    command.arg("mcp");
    if let Some(host) = host {
        command.args(["--host", host]);
    }
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Couldn't start the Executor CLI's MCP relay: {error}"))?;
    let stdin = child.stdin.take().ok_or("The MCP relay has no input.")?;
    let stdout = child.stdout.take().ok_or("The MCP relay has no output.")?;
    let stderr = child.stderr.take();
    let relay = Arc::new(Relay {
        host: host.map(str::to_string),
        _local_client: local_client,
        child: Mutex::new(child),
        stopped: AtomicBool::new(false),
        stdin: Mutex::new(stdin),
        pending: Arc::new(Mutex::new(HashMap::new())),
        next_id: AtomicU64::new(1),
        alive: Arc::new(AtomicBool::new(true)),
        last_used: Mutex::new(Instant::now()),
        stderr: Arc::new(Mutex::new(VecDeque::new())),
    });
    if let Some(stderr) = stderr {
        let tail = relay.stderr.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                let line = line.trim().to_string();
                if line.is_empty() {
                    continue;
                }
                let mut tail = lock(&tail);
                tail.push_back(line);
                while tail.len() > STDERR_LINES {
                    tail.pop_front();
                }
            }
        });
    }
    {
        let weak = Arc::downgrade(&relay);
        let pending = relay.pending.clone();
        let alive = relay.alive.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                let is_reply = message.get("result").is_some() || message.get("error").is_some();
                if is_reply {
                    if let Some(id) = message.get("id").and_then(Value::as_u64) {
                        if let Some(sender) = lock(&pending).remove(&id) {
                            let _ = sender.send(message);
                        }
                    }
                } else if message.get("method").is_some() && message.get("id").is_some() {
                    if let Some(relay) = weak.upgrade() {
                        answer_server_request(&relay.stdin, &message);
                    }
                }
            }
            alive.store(false, Ordering::Relaxed);
            // Waiting requests learn it stopped.
            lock(&pending).clear();
        });
    }
    let initialized = relay.request(
        "initialize",
        json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "Ghostex", "version": env!("CARGO_PKG_VERSION") },
        }),
        INITIALIZE_WITHIN,
    );
    if let Err(failure) = initialized {
        relay.stop();
        return Err(failure.message());
    }
    relay.write(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
    start_idle_stop();
    Ok(relay)
}

/// The running relay for `host`, started when there is none (or it stopped, or the host changed).
/// One that stopped is forgotten before the new one starts, so a start that fails leaves none
/// behind to signal again.
fn ensure(executable: &Path, host: Option<&str>) -> Result<Arc<Relay>, String> {
    // A queued call may still hold a snapshot from before the owner switched.
    let check = || -> Result<(), String> {
        use super::local::Choice;
        match (super::local::choice(), host) {
            (Choice::Pinned | Choice::Legacy, None) => super::local::check_service(true),
            (Choice::Default | Choice::Legacy, Some(_)) => Ok(()),
            _ => Err("The Executor choice changed. Check its status again.".to_string()),
        }
    };
    check()?;
    let current = lock(&RELAY).clone();
    if let Some(relay) =
        current.filter(|relay| relay.alive.load(Ordering::Relaxed) && relay.host.as_deref() == host)
    {
        return Ok(relay);
    }
    let _start = lock(&START);
    check()?;
    let current = lock(&RELAY).take();
    if let Some(relay) = current {
        if relay.alive.load(Ordering::Relaxed) && relay.host.as_deref() == host {
            *lock(&RELAY) = Some(relay.clone());
            return Ok(relay);
        }
        relay.stop();
    }
    let relay = start(executable, host)?;
    *lock(&RELAY) = Some(relay.clone());
    Ok(relay)
}

/// One JSON-RPC request through the relay. A request that never reached a relay that had
/// stopped goes to a new one; a tool call the relay took before it stopped is not sent again,
/// since it may have run (after the user approved it, say), and the agent is told so.
pub(super) fn request(
    executable: &Path,
    host: Option<&str>,
    method: &str,
    params: Value,
    timeout: Duration,
) -> Result<Value, String> {
    let relay = ensure(executable, host)?;
    match relay.request(method, params.clone(), timeout) {
        Ok(result) => Ok(result),
        // Its input is closed: it stopped, and never read this request.
        Err(Failure::NotSent(_)) => {
            relay.alive.store(false, Ordering::Relaxed);
            ensure(executable, host)?
                .request(method, params, timeout)
                .map_err(Failure::message)
        }
        Err(Failure::Lost(_)) if method == "tools/call" => Err(
            "The Executor CLI's relay stopped during the call, so Ghostex can't tell whether it ran and didn't send it again. Check with a read before trying again."
                .to_string(),
        ),
        // A read (the tool list) is safe to ask again.
        Err(Failure::Lost(_)) => ensure(executable, host)?
            .request(method, params, timeout)
            .map_err(Failure::message),
        Err(failure) => Err(failure.message()),
    }
}

/// Stops the relay (a sign-in or sign-out changed what it would reach, or gxserver exits).
pub(crate) fn stop() {
    let _start = lock(&START);
    let relay = lock(&RELAY).take();
    if let Some(relay) = relay {
        relay.stop();
    }
}

/// Stops the relay once nothing used it for 15 minutes; the next call starts it again.
fn start_idle_stop() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        std::thread::spawn(|| loop {
            std::thread::sleep(IDLE_CHECK_EVERY);
            let idle = lock(&RELAY).as_ref().is_some_and(|relay| {
                lock(&relay.pending).is_empty()
                    && lock(&relay.last_used).elapsed() >= IDLE_STOP_AFTER
            });
            if idle {
                stop();
            }
        });
    });
}
