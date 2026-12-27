//! Talking to the Claude Code process: control requests, answers and the spool.

use super::*;

pub(super) const CLAUDE_CTRL_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) struct ClaudeTransport {
    pub(super) stdin: Mutex<Option<ChildStdin>>,
    next_id: AtomicU64,
    pub(super) pending: Mutex<HashMap<String, mpsc::Sender<Value>>>,
    spool: Mutex<SpoolWriter>,
}

impl ClaudeTransport {
    pub(super) fn new(stdin: ChildStdin, session_id: &str) -> Self {
        Self {
            stdin: Mutex::new(Some(stdin)),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            spool: Mutex::new(SpoolWriter::open(session_id)),
        }
    }

    pub(super) fn write_json(&self, message: &Value) -> Result<(), String> {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err("Claude stdio stdin is closed.".to_string());
        };
        let encoded = serde_json::to_string(message).map_err(|e| e.to_string())?;
        stdin
            .write_all(encoded.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("Failed writing to Claude: {e}"))
    }

    pub(super) fn close_stdin(&self) {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }

    pub(super) fn send_control_request_no_wait(&self, request: Value) -> Result<(), String> {
        let req_id = format!("gx-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let msg = json!({
            "type": "control_request",
            "request_id": req_id,
            "request": request,
        });
        self.write_json(&msg)
    }

    pub(super) fn control_request(
        &self,
        request: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let req_id = format!("gx-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = mpsc::channel();
        self.pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(req_id.clone(), tx);
        let msg = json!({
            "type": "control_request",
            "request_id": req_id,
            "request": request,
        });
        if let Err(err) = self.write_json(&msg) {
            self.pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&req_id);
            return Err(err);
        }
        match rx.recv_timeout(timeout) {
            Ok(resp) => {
                let inner = resp.get("response").unwrap_or(&Value::Null);
                if inner.get("subtype").and_then(Value::as_str) == Some("error") {
                    let message = inner
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("Claude control request failed");
                    Err(message.to_string())
                } else {
                    Ok(inner.get("response").cloned().unwrap_or(Value::Null))
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("Claude exited before answering the control request.".to_string())
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                self.pending
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&req_id);
                Err("Claude control request timed out.".to_string())
            }
        }
    }

    pub(super) fn control_respond_allow(
        &self,
        request_id: &str,
        updated_input: Value,
        tool_use_id: Option<&str>,
    ) -> Result<(), String> {
        let mut body = Map::new();
        body.insert("behavior".to_string(), json!("allow"));
        body.insert("updatedInput".to_string(), updated_input);
        if let Some(id) = tool_use_id.filter(|s| !s.is_empty()) {
            body.insert("toolUseID".to_string(), json!(id));
        }
        // Never send `updatedPermissions` so auto-approvals stay allow-once and nothing is saved
        // inside Claude's settings.
        let msg = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": request_id,
                "response": Value::Object(body),
            }
        });
        self.write_json(&msg)
    }

    pub(super) fn control_respond_deny(
        &self,
        request_id: &str,
        message: &str,
        interrupt: bool,
        tool_use_id: Option<&str>,
    ) -> Result<(), String> {
        let mut body = Map::new();
        body.insert("behavior".to_string(), json!("deny"));
        body.insert("message".to_string(), json!(message));
        if interrupt {
            body.insert("interrupt".to_string(), json!(true));
        }
        if let Some(id) = tool_use_id.filter(|s| !s.is_empty()) {
            body.insert("toolUseID".to_string(), json!(id));
        }
        let msg = json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": request_id,
                "response": Value::Object(body),
            }
        });
        self.write_json(&msg)
    }

    /// Answers a question Claude itself asks (`request_user_dialog`).
    pub(super) fn control_respond_dialog(
        &self,
        request_id: &str,
        answer: Value,
    ) -> Result<(), String> {
        self.write_json(&json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": request_id,
                "response": answer,
            }
        }))
    }

    /// Lets go of a request nobody answered.
    pub(super) fn control_drop_request(&self, request: &PendingClaudeRequest, message: &str) {
        let tool_use_id = request.tool_use_id.as_deref();
        let _ = if model_switch_question::is_model_switch_id(tool_use_id) {
            self.control_respond_dialog(&request.request_id, model_switch_question::cancelled())
        } else if request.elicitation.is_some() {
            self.control_respond_dialog(&request.request_id, elicitation::cancelled())
        } else {
            self.control_respond_deny(&request.request_id, message, false, tool_use_id)
        };
    }

    pub(super) fn spool_event(&self, event: &Value) {
        if let Ok(mut spool) = self.spool.lock() {
            spool.append(event);
        }
    }
}
