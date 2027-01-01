//! Talking to the agent's process over ACP.

use std::time::Instant;

use super::*;

pub(super) const ACP_LOAD_TIMEOUT: Duration = Duration::from_secs(90);
pub(super) const ACP_RPC_TIMEOUT: Duration = Duration::from_secs(30);

const TIMED_OUT_LEAD: &str = "Native host request `";

/// How often a wait for an answer looks whether the agent is still there.
const ENDED_CHECK_EVERY: Duration = Duration::from_millis(50);

/// How long a shared agent may take to read a message. Longer than gxserver waits for the host's
/// answer (acp/channel.rs `send_while`), which then tells the user that nobody confirmed it.
const TAKEN_TIMEOUT: Duration = Duration::from_secs(50);

pub(super) struct AcpTransport {
    pub(super) stdin: Mutex<Option<ChildStdin>>,
    next_id: AtomicU64,
    pub(super) pending: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    spool: Mutex<SpoolWriter>,
    /// The agent closed its output: nothing answers any more.
    ended: AtomicBool,
    /// The chat's agent is one that other chats run in too (acp/agy_share/).
    shared: AtomicBool,
    /// The newest message a shared agent is known to have taken, by its request id.
    taken: AtomicU64,
}

impl AcpTransport {
    pub(super) fn new(stdin: ChildStdin, session_id: &str) -> Self {
        Self::with_spool(stdin, SpoolWriter::open(session_id))
    }

    fn with_spool(stdin: ChildStdin, spool: SpoolWriter) -> Self {
        Self {
            stdin: Mutex::new(Some(stdin)),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            spool: Mutex::new(spool),
            ended: AtomicBool::new(false),
            shared: AtomicBool::new(false),
            taken: AtomicU64::new(0),
        }
    }

    fn write_json(&self, message: &Value) -> Result<(), String> {
        let mut guard = self
            .stdin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err("Native host stdin is closed.".to_string());
        };
        let encoded = serde_json::to_string(message).map_err(|e| e.to_string())?;
        stdin
            .write_all(encoded.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("Failed writing to Native host: {e}"))
    }

    pub(super) fn close_stdin(&self) {
        let mut guard = self
            .stdin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }

    pub(super) fn note_shared(&self) {
        self.shared.store(true, Ordering::Release);
    }

    /// A shared agent has the message with this request id, and so every one before it.
    pub(super) fn note_taken(&self, id: u64) {
        self.taken.fetch_max(id, Ordering::AcqRel);
    }

    /// Hands the agent a message of the user's. An error means that it did not get it.
    ///
    /// CDXC:AgentProviders 2027-01-01 WHY:
    /// What the host starts in place of a shared agent takes every line, also in the half second after that agent died, so a message sent then was reported as delivered and was gone (an agent of the chat's own is no longer there to write to). So a message counts as delivered only once it was written to the agent itself. One that was not goes back to gxserver, which sends it when the agent is there again.
    pub(super) fn start_prompt(
        &self,
        params: Value,
    ) -> Result<(u64, mpsc::Receiver<Value>), String> {
        let (id, rx) = self.start_call("session/prompt", params)?;
        let until = Instant::now() + TAKEN_TIMEOUT;
        while self.shared.load(Ordering::Acquire) && Instant::now() < until {
            // Read before the look for the news: the last of it was heard by then.
            let ended = self.ended();
            let taken = self.taken.load(Ordering::Acquire) >= id;
            if taken || !self.is_open(id) {
                break;
            }
            if ended {
                self.forget(id);
                return Err("ACP_AGENT_RESTARTING".to_string());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok((id, rx))
    }

    fn is_open(&self, id: u64) -> bool {
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains_key(&id)
    }

    /// The chat is at `level` now, which says whether it may stay in a shared agent.
    pub(super) fn note_level(&self, level: AcpApprovalLevel) {
        if self.shared.load(Ordering::Acquire) {
            let may_stay = level == AcpApprovalLevel::FullAccess;
            let _ = self.notify(super::agy_share::MAY_STAY, json!(may_stay));
        }
    }

    pub(super) fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.write_json(&msg)
    }

    pub(super) fn start_call(
        &self,
        method: &str,
        params: Value,
    ) -> Result<(u64, mpsc::Receiver<Value>), String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, tx);
        let msg = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        if let Err(err) = self.write_json(&msg) {
            self.pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&id);
            return Err(err);
        }
        Ok((id, rx))
    }

    pub(super) fn finish_call(
        &self,
        id: u64,
        method: &str,
        rx: mpsc::Receiver<Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        match rx.recv_timeout(timeout) {
            Ok(answer) => read_answer(answer),
            Err(_) => {
                self.forget(id);
                Err(timed_out(method))
            }
        }
    }

    fn forget(&self, id: u64) {
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&id);
    }

    /// The agent's output has closed, after everything in it was read.
    pub(super) fn note_ended(&self) {
        self.ended.store(true, Ordering::Release);
    }

    pub(super) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    /// One request and its answer. An agent that closes meanwhile ends the wait at once.
    ///
    /// CDXC:AgentProviders 2026-12-31 WHY:
    /// An agent that closed while it opened a saved conversation left the chat on Starting for the whole 90 seconds of `session/load`, and one that closed during `initialize` for 30, though nothing could answer any more.
    pub(super) fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let (id, rx) = self.start_call(method, params)?;
        let until = Instant::now() + timeout;
        loop {
            // Read before the look for an answer: the last one is in the channel by then.
            let ended = self.ended();
            match rx.recv_timeout(
                ENDED_CHECK_EVERY.min(until.saturating_duration_since(Instant::now())),
            ) {
                Ok(answer) => return read_answer(answer),
                Err(_) if ended => {
                    self.forget(id);
                    return Err(format!("The agent closed before it answered `{method}`."));
                }
                Err(_) if Instant::now() >= until => {
                    self.forget(id);
                    return Err(timed_out(method));
                }
                Err(_) => {}
            }
        }
    }

    pub(super) fn respond_to_agent(&self, rpc_id: Value, result: Value) -> Result<(), String> {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "result": result,
        });
        self.write_json(&msg)
    }

    pub(super) fn respond_error_to_agent(&self, rpc_id: Value, code: i64, message: &str) {
        let msg = json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "error": { "code": code, "message": message },
        });
        let _ = self.write_json(&msg);
    }

    pub(super) fn spool_event(&self, event: &Value) {
        if let Ok(mut spool) = self.spool.lock() {
            spool.append(event);
        }
    }
}

/// How a wait for an answer ends that ran out of time.
fn timed_out(method: &str) -> String {
    format!("{TIMED_OUT_LEAD}{method}` timed out.")
}

/// Whether `error` is [`timed_out`], not an agent's own words that end alike.
pub(super) fn is_timed_out(error: &str) -> bool {
    error.starts_with(TIMED_OUT_LEAD) && error.ends_with(" timed out.")
}

/// The result in an agent's answer, or its error in words.
fn read_answer(answer: Value) -> Result<Value, String> {
    let Some(error) = answer.get("error") else {
        return Ok(answer.get("result").cloned().unwrap_or(Value::Null));
    };
    let message = extract_jsonrpc_error_message(error, "Native host request failed");
    // ACP's `auth_required` error code. agy (and other ACP agents) send it with
    // wording the sign-in check does not know, so name it, and the failed-start
    // and turn notices offer sign-in instead of a generic failure.
    let auth_required = error.get("code").and_then(Value::as_i64) == Some(ACP_AUTH_REQUIRED_CODE);
    if auth_required && !super::startup_error::looks_like_auth_error(&message) {
        Err(format!("Authentication required: {message}"))
    } else {
        Err(message)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A message called delivered that no agent got is lost, and one sent again that an agent did
    /// get is doubled; both look like an ordinary chat.
    #[test]
    fn a_message_to_a_shared_agent_is_delivered_once_the_agent_has_it() {
        // Stands for the link: it takes every line, whatever became of the agent behind it.
        let mut link = Command::new("cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = link.stdin.take().unwrap();
        let transport = Arc::new(AcpTransport::with_spool(stdin, SpoolWriter::nowhere()));
        // An agent of the chat's own has it as soon as it was written.
        assert!(transport.start_prompt(json!({})).is_ok());

        transport.note_shared();
        let later = |tell: fn(&AcpTransport)| {
            let transport = transport.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(50));
                tell(&transport);
            })
        };
        let told = later(|it| it.note_taken(2));
        let (id, _answer) = transport.start_prompt(json!({})).unwrap();
        assert_eq!(id, 2);
        told.join().unwrap();

        // The agent is gone before it got the next one, which then waits for the new one.
        let told = later(AcpTransport::note_ended);
        let refused = transport.start_prompt(json!({})).map(|(id, _)| id);
        assert_eq!(refused, Err("ACP_AGENT_RESTARTING".to_string()));
        assert!(!transport.is_open(3));
        told.join().unwrap();
        // The news that it had this one was the last it said.
        transport.note_taken(4);
        assert!(transport.start_prompt(json!({})).is_ok());
        transport.close_stdin();
        link.wait().unwrap();
    }
}
