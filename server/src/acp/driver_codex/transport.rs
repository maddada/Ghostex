//! Talking to the Codex process: calls, replies and the spool.

use super::*;

pub(super) const CODEX_RPC_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct CodexTransport {
    pub(super) stdin: Mutex<Option<Box<dyn Write + Send>>>,
    /// The Codex on the other side is one several chats share.
    shared: bool,
    /// This chat's connection to a shared Codex ended without being asked to.
    ended: AtomicBool,
    next_id: AtomicU64,
    pub(super) pending: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    /// Requests whose answers stay out of the spool file (`spool_reply`).
    unspooled: Mutex<std::collections::HashSet<u64>>,
    spool: Mutex<SpoolWriter>,
}

impl CodexTransport {
    pub(super) fn new(stdin: Box<dyn Write + Send>, session_id: &str, shared: bool) -> Self {
        Self {
            shared,
            stdin: Mutex::new(Some(stdin)),
            ended: AtomicBool::new(false),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            unspooled: Mutex::new(std::collections::HashSet::new()),
            spool: Mutex::new(SpoolWriter::open(session_id)),
        }
    }

    fn write_json(&self, message: &Value) -> Result<(), String> {
        // A call made after the reader let all waiting ones go would wait out its full time.
        if self.has_ended() {
            return Err("Codex app-server has ended.".to_string());
        }
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err("Codex app-server stdin is closed.".to_string());
        };
        let encoded = serde_json::to_string(message).map_err(|e| e.to_string())?;
        stdin
            .write_all(encoded.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| {
                self.set_ended();
                format!("Failed writing to Codex app-server: {e}")
            })
    }

    /// From here on nothing answers any more. Only a shared Codex is followed this way.
    pub(super) fn set_ended(&self) {
        self.ended.store(self.shared, Ordering::Release);
    }

    pub(super) fn has_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(super) fn close_stdin(&self) {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }

    pub(super) fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    pub(super) fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        self.call_with_code(method, params, timeout)
            .map_err(|err| err.message)
    }

    /// `call`, keeping the JSON-RPC error code Codex answered with (`None` when the request got
    /// no answer at all).
    pub(super) fn call_with_code(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CodexRpcError> {
        let no_answer = |message: String| CodexRpcError {
            code: None,
            message,
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(id, tx);
        if matches!(method, "config/read" | "configRequirements/read") {
            self.unspooled
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(id);
        }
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
            return Err(no_answer(err));
        }
        match rx.recv_timeout(timeout) {
            Ok(resp) => {
                if let Some(error) = resp.get("error") {
                    let message = error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Codex RPC failed");
                    Err(CodexRpcError {
                        code: error.get("code").and_then(Value::as_i64),
                        message: message.to_string(),
                    })
                } else {
                    Ok(resp.get("result").cloned().unwrap_or(Value::Null))
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(no_answer(format!(
                "Codex app-server exited before answering `{method}`."
            ))),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&id);
                Err(no_answer(format!("Codex RPC `{method}` timed out.")))
            }
        }
    }

    pub(super) fn respond(&self, rpc_id: Value, result: Value) -> Result<(), String> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "result": result,
        }))
    }

    pub(super) fn respond_error(&self, rpc_id: Value, code: i64, message: &str) {
        let _ = self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "error": { "code": code, "message": message },
        }));
    }

    /// Spools one message from Codex, without the result of a config read.
    ///
    /// CDXC:AgentSandbox 2026-11-30 WHY:
    /// Security review of PR #877: `config/read` with its layers answers with the user's whole Codex config, the tokens under `[mcp_servers.*.env]` included, twice per start, and every reply went into the chat's spool file. The file is owner-only and nothing reads those answers from it, so they are left out.
    pub(super) fn spool_reply(&self, message: &Value) {
        let config_answer = message
            .get("id")
            .and_then(Value::as_u64)
            .filter(|_| message.get("method").is_none())
            .is_some_and(|id| {
                self.unspooled
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&id)
            });
        if config_answer && message.get("result").is_some() {
            self.spool_event(&json!({
                "id": message.get("id"),
                "result": "(Codex config: not kept in this log)",
            }));
        } else {
            self.spool_event(message);
        }
    }

    pub(super) fn spool_event(&self, event: &Value) {
        if let Ok(mut spool) = self.spool.lock() {
            spool.append(event);
        }
    }
}

/// A JSON-RPC error answer from Codex.
pub(super) struct CodexRpcError {
    /// The error's `code`; `None` when Codex did not answer (it exited, or the request timed out).
    pub(super) code: Option<i64>,
    pub(super) message: String,
}

/// Whether `err` is Codex's answer to a request it does not know: code -32600 (invalid request)
/// or -32601 (method not found), with its own "Invalid request: unknown variant `<method>`" at
/// the start of the message (codex-cli 0.172.0 answers that for any method it has not got), or
/// the standard "Method not found" as the whole message. Codex's config errors carry -32603 and
/// quote the file, so neither the code nor a line of the file holding either text is taken for
/// an old Codex.
pub(super) fn codex_lacks_method(err: &CodexRpcError, method: &str) -> bool {
    let text = err.message.trim();
    matches!(err.code, Some(-32600 | -32601))
        && (text.starts_with(&format!("Invalid request: unknown variant `{method}`"))
            || text
                .trim_end_matches('.')
                .eq_ignore_ascii_case("method not found"))
}

/// Whether what Codex printed before it exited is its refusal of `--stdio`, the argument every
/// release before 0.136.0 lacks: a line that starts with the argument parser's own
/// "error: unexpected argument '--stdio'". Codex quotes config lines on stderr after a timestamp
/// or a `1 | ` margin, so a config file holding the text does not match.
pub(super) fn codex_refused_stdio(stderr_head: &str) -> bool {
    stderr_head
        .lines()
        .any(|line| line.starts_with("error: unexpected argument '--stdio'"))
}
