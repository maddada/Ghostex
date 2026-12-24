//! Native `codex app-server --stdio` JSON-RPC driver for `ghostex acp-host --agent codex`.
//!
//! Speaks Codex's structured app-server protocol directly in Rust (zero Node/Bun wrapper),
//! enforcing Ghostex's four live approval levels (`Ask`, `Auto-edits`, `Auto`, `Full access`) with
//! one-time `"accept"` decisions (never `"acceptForSession"`), supporting `requestUserInput`
//! questions, local image attachments, models & reasoning efforts, live streaming/thinking/tool
//! progress, token usage, `gxserver` reload survival inside `zmx`, and Switch to Terminal
//! (`codex resume <threadId>`).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::{json, Map, Value};

use super::approval::{
    canonicalize_writable_roots, evaluate_permission, AcpApprovalLevel, AcpPermissionOption,
    PermissionDecision,
};
use super::host::{
    append_bounded, end_live_segment, exec_interactive_cli, now_iso_rfc3339, now_ms,
    GxserverEndpoint, HostArgs, PendingPermission, SpoolWriter, TerminationSignalGuard,
    LIVE_STREAM_MAX_CHARS, POLL_RETRY_DELAY,
};
use super::spec::{
    account_codex_bin, build_acp_server_argv, is_allowed_connector_env_key,
    transcript_path_for_session, AcpAgentSpec,
};

const CODEX_RPC_TIMEOUT: Duration = Duration::from_secs(30);

/// Why Codex did not start, for the failed-start card and the log: what Codex printed on stderr
/// first (so the log's first line is Codex's own words), then whether it exited or why
/// `initialize` failed.
///
/// CDXC:AgentProviders 2026-11-27 WHY:
/// GitHub #782: a Codex Native chat that could not start reported only "Codex RPC `initialize`
/// timed out", because a Codex that exits at once leaves `initialize` waiting out its 30 seconds;
/// what Codex itself printed (its config error, a missing library, a refused flag) went only to
/// the host's spool. The card and the `piChatChannel.startupError` log line now carry it.
fn startup_failure_message(
    init_error: &str,
    exited: Option<std::process::ExitStatus>,
    stderr_head: &str,
) -> String {
    let lead = match exited {
        Some(status) => format!("Codex app-server stopped before it started ({status})"),
        None => format!("Codex app-server initialize failed: {init_error}"),
    };
    let said = stderr_head.trim();
    if said.is_empty() {
        lead
    } else {
        format!("{said}\n{lead}")
    }
}

#[path = "driver_codex_rewind.rs"]
mod rewind;

#[path = "driver_codex_clear.rs"]
mod clear;

#[path = "driver_codex_keep_default.rs"]
mod keep_default;

#[path = "driver_codex_turn_options.rs"]
mod turn_options;

#[path = "driver_codex_notices.rs"]
mod notices;

#[path = "driver_codex_recovery.rs"]
mod recovery;

#[path = "driver_codex_standing_role.rs"]
mod standing_role;

struct CodexTransport {
    stdin: Mutex<Option<ChildStdin>>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<u64, mpsc::Sender<Value>>>,
    /// Requests whose answers stay out of the spool file (`spool_reply`).
    unspooled: Mutex<std::collections::HashSet<u64>>,
    spool: Mutex<SpoolWriter>,
}

impl CodexTransport {
    fn new(stdin: ChildStdin, session_id: &str) -> Self {
        Self {
            stdin: Mutex::new(Some(stdin)),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            unspooled: Mutex::new(std::collections::HashSet::new()),
            spool: Mutex::new(SpoolWriter::open(session_id)),
        }
    }

    fn write_json(&self, message: &Value) -> Result<(), String> {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        let Some(stdin) = guard.as_mut() else {
            return Err("Codex app-server stdin is closed.".to_string());
        };
        let encoded = serde_json::to_string(message).map_err(|e| e.to_string())?;
        stdin
            .write_all(encoded.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("Failed writing to Codex app-server: {e}"))
    }

    fn close_stdin(&self) {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }

    fn notify(&self, method: &str, params: Value) -> Result<(), String> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        }))
    }

    fn call(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        self.call_with_code(method, params, timeout)
            .map_err(|err| err.message)
    }

    /// `call`, keeping the JSON-RPC error code Codex answered with (`None` when the request got
    /// no answer at all).
    fn call_with_code(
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

    fn respond(&self, rpc_id: Value, result: Value) -> Result<(), String> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": rpc_id,
            "result": result,
        }))
    }

    fn respond_error(&self, rpc_id: Value, code: i64, message: &str) {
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
    fn spool_reply(&self, message: &Value) {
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

    fn spool_event(&self, event: &Value) {
        if let Ok(mut spool) = self.spool.lock() {
            spool.append(event);
        }
    }
}

#[derive(Clone, Debug)]
struct McpElicitationField {
    key: String,
    field_type: String,
    multi_select: bool,
    /// Wire values corresponding 1:1 with the question's display `options` (so titled `oneOf`
    /// `[{ const, title }]` and legacy `enum` + `enumNames` send the wire value, never the display
    /// title).
    option_values: Vec<String>,
}

#[derive(Clone, Debug)]
enum CodexRequestKind {
    CommandApproval,
    FileChangeApproval,
    PermissionsApproval {
        permissions: Value,
    },
    UserInput {
        questions: Vec<Value>,
    },
    McpElicitation {
        fields: Vec<McpElicitationField>,
        questions: Vec<Value>,
    },
}

#[derive(Clone, Debug)]
struct PendingCodexRequest {
    rpc_id: Value,
    kind: CodexRequestKind,
    tool_name: String,
    summary: String,
    tool_use_id: Option<String>,
    reason: Option<String>,
    /// The Codex thread that asked (the lead's or a sub-agent's), from `params.threadId`.
    thread_id: Option<String>,
}

impl PendingCodexRequest {
    fn is_question(&self) -> bool {
        match &self.kind {
            CodexRequestKind::UserInput { .. } => true,
            CodexRequestKind::McpElicitation { questions, .. } => !questions.is_empty(),
            _ => false,
        }
    }

    fn to_ghostex_prompt(&self) -> Value {
        if let CodexRequestKind::UserInput { questions }
        | CodexRequestKind::McpElicitation { questions, .. } = &self.kind
        {
            if !questions.is_empty() {
                let formatted: Vec<Value> = questions
                    .iter()
                    .map(|q| {
                        let options = q
                            .get("options")
                            .and_then(Value::as_array)
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|opt| {
                                        let label = opt.get("label").and_then(Value::as_str)?;
                                        let mut item = json!({ "label": label });
                                        if let Some(desc) =
                                            opt.get("description").and_then(Value::as_str)
                                        {
                                            item["description"] = json!(desc);
                                        }
                                        Some(item)
                                    })
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        json!({
                            "question": q.get("question").and_then(Value::as_str).unwrap_or("Choose an option."),
                            "header": q.get("header").and_then(Value::as_str).unwrap_or("Question"),
                            "multiSelect": q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
                            "allowCustom": q.get("isOther").and_then(Value::as_bool).unwrap_or(true),
                            "options": options,
                        })
                    })
                    .collect();
                return json!({
                    "kind": "question",
                    "toolUseId": self.tool_use_id,
                    "questions": formatted,
                });
            }
        }
        let mut prompt = json!({
            "kind": "approval",
            "tool": self.tool_name,
            "summary": self.summary,
            "toolUseId": self.tool_use_id,
            "options": [
                { "optionId": "accept", "label": "Allow", "kind": "allow_once" },
                { "optionId": "decline", "label": "Deny", "kind": "reject_once" }
            ],
        });
        if let Some(reason) = self.reason.as_deref().filter(|s| !s.trim().is_empty()) {
            prompt["reason"] = json!(reason);
        }
        prompt
    }

    fn to_activity_permission(&self) -> PendingPermission {
        PendingPermission {
            rpc_id: self.rpc_id.clone(),
            tool_name: self.tool_name.clone(),
            summary: self.summary.clone(),
            tool_use_id: self.tool_use_id.clone(),
            reason: self.reason.clone(),
            is_question: self.is_question(),
            options: vec![
                AcpPermissionOption {
                    option_id: "accept".to_string(),
                    name: "Allow".to_string(),
                    kind: "allow_once".to_string(),
                },
                AcpPermissionOption {
                    option_id: "decline".to_string(),
                    name: "Deny".to_string(),
                    kind: "reject_once".to_string(),
                },
            ],
            custom_prompt_override: Some(self.to_ghostex_prompt()),
        }
    }
}

const TURN_ID_HISTORY_CAP: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CodexDenyMode {
    None,
    HomeOrGbot,
    GbotApi,
}

fn codex_error_info_code(info: Option<&Value>) -> Option<String> {
    match info? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Object(map) => map.keys().next().cloned(),
        _ => None,
    }
}

/// The text of a Codex `TurnError` (`message`, then `additionalDetails` when Codex gave any).
fn codex_error_text(err: &Value) -> Option<String> {
    let msg = err
        .get("message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| !m.is_empty())?;
    match err
        .get("additionalDetails")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|d| !d.is_empty() && !msg.contains(*d))
    {
        Some(details) => Some(format!("{msg}\n{details}")),
        None => Some(msg.to_string()),
    }
}

/// A JSON-RPC error answer from Codex.
struct CodexRpcError {
    /// The error's `code`; `None` when Codex did not answer (it exited, or the request timed out).
    code: Option<i64>,
    message: String,
}

/// Whether `err` is Codex's answer to a request it does not know: code -32600 (invalid request)
/// or -32601 (method not found), with its own "Invalid request: unknown variant `<method>`" at
/// the start of the message (codex-cli 0.172.0 answers that for any method it has not got), or
/// the standard "Method not found" as the whole message. Codex's config errors carry -32603 and
/// quote the file, so neither the code nor a line of the file holding either text is taken for
/// an old Codex.
fn codex_lacks_method(err: &CodexRpcError, method: &str) -> bool {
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
fn codex_refused_stdio(stderr_head: &str) -> bool {
    stderr_head
        .lines()
        .any(|line| line.starts_with("error: unexpected argument '--stdio'"))
}

/// The failed-start message of a Codex too old for this chat; the card for it offers Update Codex
/// (`startup_error::CODEX_TOO_OLD_TAIL`).
fn codex_too_old_message(why: &str) -> String {
    format!(
        "The Codex installed here is too old {why}, so the chat was not started. {}",
        super::startup_error::CODEX_TOO_OLD_TAIL
    )
}

/// Codex's refusal to resume or fork an archived thread ("session <id> is archived", or its
/// advice to run `codex unarchive`).
fn codex_thread_is_archived_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    if lower.contains("codex unarchive") {
        return true;
    }
    lower.match_indices("session ").any(|(at, word)| {
        let mut words = lower[at + word.len()..].split_whitespace();
        words.next().is_some()
            && words.next() == Some("is")
            && words
                .next()
                .is_some_and(|w| w.trim_end_matches(|c: char| !c.is_alphanumeric()) == "archived")
    })
}

/// Takes the pending requests the lead's turn leaves orphaned when it completes: its own and
/// those with no thread. A sub-agent's request stays: that thread can outlive the lead's turn.
fn take_own_thread_requests(s: &mut CodexState) -> Vec<PendingCodexRequest> {
    let own = s.thread_id.clone();
    let (mine, others): (VecDeque<_>, VecDeque<_>) = s
        .pending_requests
        .drain(..)
        .partition(|req| req.thread_id.is_none() || own.is_none() || req.thread_id == own);
    s.pending_requests = others;
    mine.into_iter().collect()
}

/// How long Codex may keep retrying one turn (`error { willRetry: true }` with no progress in
/// between) before Ghostex ends the turn with the last retry's error.
const CODEX_RETRY_BUDGET: Duration = Duration::from_secs(10 * 60);

fn codex_model_is_available(available_models: &Value, requested: &str) -> bool {
    let Some(arr) = available_models.as_array() else {
        return true;
    };
    if arr.is_empty() {
        return true;
    }
    arr.iter().any(|entry| {
        ["modelId", "id", "model", "slug"]
            .iter()
            .filter_map(|key| entry.get(*key).and_then(Value::as_str))
            .any(|candidate| candidate.eq_ignore_ascii_case(requested))
    })
}

fn push_capped_turn_id(ring: &mut VecDeque<String>, tid: String) {
    if ring.iter().any(|existing| existing == &tid) {
        return;
    }
    while ring.len() >= TURN_ID_HISTORY_CAP {
        ring.pop_front();
    }
    ring.push_back(tid);
}

fn remove_turn_id(ring: &mut VecDeque<String>, tid: &str) -> bool {
    if let Some(pos) = ring.iter().position(|existing| existing == tid) {
        ring.remove(pos);
        true
    } else {
        false
    }
}

/// Compute the Ghostex server-generated Codex permission profile name for `(deny_mode, level,
/// read_only)`: always the MOST restrictive of the level's sandbox, `--read-only`, and the deny
/// profile (a deny profile adds denies on top of the level and NEVER widens `readOnly` or
/// `workspaceWrite` to `"/"="write"` or network-enabled).
fn desired_codex_profile(
    deny_mode: CodexDenyMode,
    level: AcpApprovalLevel,
    read_only: bool,
) -> Option<&'static str> {
    match deny_mode {
        CodexDenyMode::None => None,
        CodexDenyMode::GbotApi => {
            if read_only {
                Some("ghostex-api-ro")
            } else {
                Some("ghostex-api-ws")
            }
        }
        CodexDenyMode::HomeOrGbot => {
            if read_only {
                Some("ghostex-ro")
            } else if level == AcpApprovalLevel::FullAccess {
                Some("ghostex-full")
            } else {
                Some("ghostex-ws")
            }
        }
    }
}

struct CodexState {
    thread_id: Option<String>,
    // Only thread/start in this host, before any turn was attempted, can safely
    // start over when changing permission profiles. Missing history is not a draft.
    unprompted: bool,
    thread_path: Option<String>,
    active_turn_id: Option<String>,
    awaiting_turn_start: bool,
    ignored_turn_ids: VecDeque<String>,
    completed_turn_ids: VecDeque<String>,
    working: bool,
    last_turn_interrupted: bool,
    last_turn_stop_error: Option<String>,
    last_error: Option<(Option<String>, String)>,
    compacting: bool,
    compacting_started_at: Option<String>,
    /// When Codex began its current run of `error { willRetry: true }` notices (reconnects,
    /// overloaded or 5xx retries), and the last such message. Cleared by any sign of progress.
    retry_started_at: Option<Instant>,
    retry_message: Option<String>,
    recovery: Option<recovery::Recovery>,
    approval_level: AcpApprovalLevel,
    use_cli_default: bool,
    read_only: bool,
    deny_mode: CodexDenyMode,
    active_profile: Option<&'static str>,
    /// True when a mid-turn upgrade needs a different Ghostex deny profile; applied deterministically
    /// at the next turn boundary (by restarting `app-server` and resuming the thread).
    pending_profile_reload: bool,
    /// The profile of the user's own (by name) a chat may not run on, and the sentence the card's
    /// Details show: a thread opened on it showed a writable folder that cannot be kept in place
    /// (`keep_default::keep_reply_roots`), or Codex ran no command on it and still opened a thread
    /// that can write. The chat starts read-only while Codex's config names that profile.
    keep_blocked: Option<(String, String)>,
    /// Non-empty when restarting/resuming `app-server` under the new approval profile failed
    /// (fail-closed: refuses new turns and surfaces a visible error notice instead of running looser).
    fatal_error: Option<String>,
    developer_instructions: Option<String>,
    cwd: PathBuf,
    writable_roots: Vec<PathBuf>,
    current_model: Option<String>,
    current_effort: Option<String>,
    /// Fast mode and Plan mode, sent with every turn.
    turn_options: turn_options::CodexTurnOptions,
    /// What Codex reported beside its replies, shown as the chat's notice card.
    notices: notices::CodexNotices,
    available_models: Value,
    pending_requests: VecDeque<PendingCodexRequest>,
    file_change_items: HashMap<String, Value>,
    live_stream_text: String,
    live_stream_started_at: Option<String>,
    live_thought_text: String,
    live_thought_started_at: Option<String>,
    live_tool_label: Option<String>,
    live_tool_detail: Option<String>,
    live_tool_started_at: Option<String>,
    usage_used_tokens: Option<u64>,
    usage_window_size: Option<u64>,
    session_title: Option<String>,
    last_event_at_ms: i64,
    child_pid: u32,
    child_exited: bool,
}

impl CodexState {
    #[allow(clippy::too_many_arguments)]
    fn new(
        approval_level: AcpApprovalLevel,
        use_cli_default: bool,
        read_only: bool,
        deny_mode: CodexDenyMode,
        active_profile: Option<&'static str>,
        developer_instructions: Option<String>,
        cwd: PathBuf,
        writable_roots: Vec<PathBuf>,
        initial_model: Option<String>,
        initial_effort: Option<String>,
    ) -> Self {
        Self {
            thread_id: None,
            unprompted: false,
            thread_path: None,
            active_turn_id: None,
            awaiting_turn_start: false,
            ignored_turn_ids: VecDeque::new(),
            completed_turn_ids: VecDeque::new(),
            working: false,
            last_turn_interrupted: false,
            last_turn_stop_error: None,
            last_error: None,
            compacting: false,
            compacting_started_at: None,
            retry_started_at: None,
            retry_message: None,
            recovery: None,
            approval_level,
            use_cli_default,
            read_only,
            deny_mode,
            active_profile,
            pending_profile_reload: false,
            keep_blocked: None,
            fatal_error: None,
            developer_instructions,
            cwd,
            writable_roots,
            current_model: initial_model,
            current_effort: initial_effort,
            turn_options: turn_options::CodexTurnOptions::default(),
            notices: notices::CodexNotices::default(),
            available_models: Value::Array(Vec::new()),
            pending_requests: VecDeque::new(),
            file_change_items: HashMap::new(),
            live_stream_text: String::new(),
            live_stream_started_at: None,
            live_thought_text: String::new(),
            live_thought_started_at: None,
            live_tool_label: None,
            live_tool_detail: None,
            live_tool_started_at: None,
            usage_used_tokens: None,
            usage_window_size: None,
            session_title: None,
            last_event_at_ms: now_ms(),
            child_pid: 0,
            child_exited: false,
        }
    }

    fn clear_live_turn_output(&mut self) {
        self.retry_started_at = None;
        self.retry_message = None;
        self.live_stream_text.clear();
        self.live_stream_started_at = None;
        self.live_thought_text.clear();
        self.live_thought_started_at = None;
        self.live_tool_label = None;
        self.live_tool_detail = None;
        self.live_tool_started_at = None;
    }

    fn live_activity_json(&self) -> Value {
        if self.compacting {
            return json!({
                "kind": "compacting",
                "label": "Compacting conversation",
                "detectedAt": self.compacting_started_at.as_deref().unwrap_or_default(),
            });
        }
        if !self.working {
            return Value::Null;
        }
        if !self.live_stream_text.trim().is_empty() {
            return json!({
                "kind": "stream",
                "text": self.live_stream_text,
                "detectedAt": self.live_stream_started_at.as_deref().unwrap_or_default(),
            });
        }
        if let Some(label) = self
            .live_tool_label
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            return json!({
                "kind": "tool",
                "label": label,
                "detail": self.live_tool_detail,
                "detectedAt": self.live_tool_started_at.as_deref().unwrap_or_default(),
            });
        }
        if !self.live_thought_text.trim().is_empty() {
            return json!({
                "kind": "thinking",
                "text": self.live_thought_text,
                "detectedAt": self.live_thought_started_at.as_deref().unwrap_or_default(),
            });
        }
        Value::Null
    }

    fn context_usage_json(&self) -> Value {
        let Some(used) = self.usage_used_tokens.filter(|u| *u > 0) else {
            return Value::Null;
        };
        let mut obj = Map::new();
        obj.insert("usedTokens".to_string(), json!(used));
        if let Some(size) = self.usage_window_size.filter(|s| *s > 0) {
            obj.insert("windowSize".to_string(), json!(size));
            let pct = ((used as f64 / size as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u32;
            obj.insert("usedPercentage".to_string(), json!(pct));
        }
        Value::Object(obj)
    }

    fn snapshot_json(&self) -> Value {
        let transcript_path = self.thread_path.clone().or_else(|| {
            // A deferred host has no new path to publish. Keep the server's saved
            // profile path instead of replacing it with a global ID search.
            if self.child_pid == 0 {
                return None;
            }
            self.thread_id
                .as_deref()
                .and_then(|id| transcript_path_for_session("codex", id))
                .map(|p| p.to_string_lossy().to_string())
        });
        let last_error = self.last_error.as_ref().map(|(code, msg)| {
            json!({
                "code": code,
                "message": msg,
            })
        });
        let auth_error = self.last_error.as_ref().and_then(|(code, msg)| {
            (code
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case("unauthorized"))
                || super::startup_error::looks_like_auth_error(msg))
            .then_some(msg.as_str())
        });
        json!({
            "family": "codex",
            "nativeSessionId": self.thread_id,
            "working": self.working,
            "model": self.current_model,
            "effort": self.current_effort,
            "fastMode": self.turn_options.fast_on(),
            "planMode": self.turn_options.plan_mode,
            "mode": self.approval_level.as_str(),
            "modeLabel": self.approval_level.label(),
            "approvalLevel": self.approval_level.as_str(),
            "nativeMode": self.approval_level.as_str(),
            "nativeAutoActive": self.approval_level == AcpApprovalLevel::Auto,
            "nativeAutoAvailable": true,
            "availableModels": self.available_models,
            "availableModes": [
                { "id": "ask", "name": "Ask" },
                { "id": "auto-edits", "name": "Auto-edits" },
                { "id": "auto", "name": "Auto" },
                { "id": "full-access", "name": "Full permissions" }
            ],
            "configOptions": [],
            "notices": self.notices.to_json(),
            "pendingPermission": self.pending_requests.front().map(|p| p.to_ghostex_prompt()),
            "pendingPermissionCount": self.pending_requests.len(),
            "liveActivity": self.live_activity_json(),
            "contextUsage": self.context_usage_json(),
            "sessionTitle": self.session_title,
            "lastEventAtMs": self.last_event_at_ms,
            "transcriptPath": transcript_path,
            "childPid": self.child_pid,
            "childExited": self.child_exited,
            "fatalError": self.fatal_error,
            "lastError": last_error,
            "authError": auth_error,
        })
    }
}

#[derive(Clone)]
struct CodexActivityReporter {
    tx: Option<mpsc::Sender<()>>,
}

impl CodexActivityReporter {
    fn start(endpoint: Option<GxserverEndpoint>, state: Arc<Mutex<CodexState>>) -> Self {
        let Some(ep) = endpoint else {
            return Self { tx: None };
        };
        let (tx, rx) = mpsc::channel::<()>();
        thread::spawn(move || {
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let (act, sid, path, perm, interrupted, stop_error) = {
                    let s = state.lock().unwrap_or_else(|p| p.into_inner());
                    let front = s
                        .pending_requests
                        .front()
                        .map(|p| p.to_activity_permission());
                    let act = if front.is_some() {
                        "attention"
                    } else if s.working {
                        "working"
                    } else {
                        "idle"
                    };
                    (
                        act,
                        s.thread_id.clone(),
                        s.thread_path.clone(),
                        front,
                        s.last_turn_interrupted,
                        s.last_turn_stop_error.clone(),
                    )
                };
                let mut ok = ep.report_activity_with_error(
                    "codex",
                    act,
                    sid.as_deref(),
                    path.as_deref(),
                    perm.as_ref(),
                    interrupted,
                    stop_error.as_deref(),
                );
                for delay_ms in [500u64, 1_000, 2_000] {
                    if ok {
                        break;
                    }
                    match rx.recv_timeout(Duration::from_millis(delay_ms)) {
                        Ok(()) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let (act, sid, path, perm, interrupted, stop_error) = {
                                let s = state.lock().unwrap_or_else(|p| p.into_inner());
                                let front = s
                                    .pending_requests
                                    .front()
                                    .map(|p| p.to_activity_permission());
                                let act = if front.is_some() {
                                    "attention"
                                } else if s.working {
                                    "working"
                                } else {
                                    "idle"
                                };
                                (
                                    act,
                                    s.thread_id.clone(),
                                    s.thread_path.clone(),
                                    front,
                                    s.last_turn_interrupted,
                                    s.last_turn_stop_error.clone(),
                                )
                            };
                            ok = ep.report_activity_with_error(
                                "codex",
                                act,
                                sid.as_deref(),
                                path.as_deref(),
                                perm.as_ref(),
                                interrupted,
                                stop_error.as_deref(),
                            );
                        }
                    }
                }
            }
        });
        Self { tx: Some(tx) }
    }

    fn sync(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(());
        }
    }
}

struct CodexExitGuard {
    state: Arc<Mutex<CodexState>>,
    process_gen: Arc<AtomicU64>,
    my_gen: u64,
}
impl Drop for CodexExitGuard {
    fn drop(&mut self) {
        if self.process_gen.load(Ordering::Acquire) != self.my_gen {
            return;
        }
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.child_exited = true;
        s.working = false;
    }
}

struct CodexProcess {
    child: Child,
    lifetime: super::child_lifetime::ChildLifetime,
    transport: Arc<CodexTransport>,
}

/// Only an operation on the conversation may bring it out of Codex's archive.
#[derive(Clone, Copy)]
enum OpenReason {
    Maintenance,
    Continue,
}

struct CodexSpawnConfig {
    prog: String,
    argv: Vec<String>,
    acp_envs: Vec<(String, String)>,
    cwd: String,
    spool_session_id: String,
    record_target: Option<super::child_lifetime::ChildRecordTarget>,
    /// Set for a chat that runs on Ghostex's deny profiles: what decides its list.
    deny: Option<CodexDenyChat>,
}

/// A chat on Ghostex's deny profiles, as `codex_deny_paths_for_session` takes it.
struct CodexDenyChat {
    gbot_chat: bool,
    gbot_api_chat: bool,
}

/// Ghostex's permission profiles as one start of Codex gets them.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #900, finding 2: the profiles were written once, when the session's host started, and every later start of Codex by that host (a level change, a crash, a settle restart) reused them. The deny list on Linux holds the paths that exist when it is read, so a folder made after the host started stayed open for as long as the host lived, which can be days. Each start of Codex reads the list and the disk again (`CodexSpawnConfig::deny_profiles`), and the reply of the thread it opens is checked against the roots of that same reading.
struct CodexDenyProfiles {
    /// The paths the profiles hide.
    deny_paths: Vec<String>,
    /// Plain name and inline TOML body of each profile.
    defs: Vec<(&'static str, String)>,
    /// The roots each writable profile lists besides its fixed entries: what a thread open's
    /// reply may show for it.
    roots: Vec<(&'static str, crate::agents::CodexProfileRoots)>,
}

impl CodexDenyProfiles {
    fn read(cwd: &str, is_api: bool, deny_paths: Vec<String>) -> Self {
        let linux = cfg!(target_os = "linux");
        let denies: Vec<String> = deny_paths
            .iter()
            .map(|p| format!("{}=\"deny\"", crate::agents::codex_toml_string(p)))
            .collect();
        let mut ro_entries = vec!["\"/\"=\"read\"".to_string()];
        ro_entries.extend(denies.iter().cloned());
        let read_only = format!(
            "{{filesystem={{{}}}, network={{enabled=false}}}}",
            ro_entries.join(", ")
        );
        // The folders each writable profile lists so they stay in place, and the chat's folder
        // where it needs an entry (server/src/agents/codex_profile_roots.rs).
        let (defs, roots) = if is_api {
            let api_roots = crate::agents::codex_api_workspace_roots(Some(cwd), &deny_paths, linux);
            let filesystem =
                crate::agents::codex_api_workspace_filesystem(Some(cwd), &api_roots, &deny_paths);
            (
                vec![
                    ("ghostex-api-ro", read_only),
                    (
                        "ghostex-api-ws",
                        format!("{{filesystem={{{filesystem}}}, network={{enabled=true}}}}"),
                    ),
                ],
                vec![("ghostex-api-ws", api_roots)],
            )
        } else {
            let full_roots = crate::agents::codex_full_roots(Some(cwd), &deny_paths, linux);
            let full_fs =
                crate::agents::codex_bypass_filesystem_for(&full_roots, &deny_paths, linux);
            let ws_roots = crate::agents::codex_workspace_roots(Some(cwd), &deny_paths, linux);
            let ws_profile = crate::agents::codex_workspace_profile(&ws_roots, &deny_paths, true);
            (
                vec![
                    ("ghostex-ro", read_only),
                    ("ghostex-ws", ws_profile),
                    (
                        "ghostex-full",
                        format!("{{filesystem={{{full_fs}}}, network={{enabled=true}}}}"),
                    ),
                ],
                vec![("ghostex-ws", ws_roots), ("ghostex-full", full_roots)],
            )
        };
        Self {
            deny_paths,
            defs,
            roots,
        }
    }

    /// The profile `plain` as the JSON table a thread open carries
    /// (`keep_default::thread_profile_config`).
    fn table(&self, plain: &str) -> Option<Value> {
        let (_, body) = self.defs.iter().find(|(name, _)| *name == plain)?;
        crate::agents::codex_profile_table(body)
    }
}

impl CodexSpawnConfig {
    /// The deny profiles for a start of Codex now: the list and the disk as they are at this
    /// moment. `None` for a chat that has none.
    fn deny_profiles(&self) -> Option<CodexDenyProfiles> {
        let chat = self.deny.as_ref()?;
        let (is_api, deny_paths) = crate::agents::codex_deny_paths_for_session(
            Some(&self.cwd),
            chat.gbot_chat,
            chat.gbot_api_chat,
        )
        // The list was emptied in Settings since the host started: the chat keeps its profiles,
        // which the host's requests name, with nothing denied.
        .unwrap_or((chat.gbot_api_chat, Vec::new()));
        Some(CodexDenyProfiles::read(&self.cwd, is_api, deny_paths))
    }
}

/// Ask Codex for the config it would use in `cwd` and for the managed limits on this computer,
/// and read the sandbox out of them. A failed read of either is read-only: the chat still starts,
/// on the tightest profile, and the user can raise it.
fn read_codex_own_sandbox(
    transport: &CodexTransport,
    cwd: &str,
) -> (KeepDefaultPick, Option<String>) {
    let read = transport
        .call(
            "config/read",
            json!({ "cwd": cwd, "includeLayers": true }),
            CODEX_RPC_TIMEOUT,
        )
        .and_then(|config| {
            transport
                .call("configRequirements/read", json!({}), CODEX_RPC_TIMEOUT)
                .map(|requirements| (config, requirements))
        });
    match read {
        Ok((config, requirements)) => {
            let folder = std::path::Path::new(cwd);
            (
                KeepDefaultPick {
                    sandbox: keep_default::codex_own_sandbox(&config, &requirements, folder),
                    workspace: keep_default::codex_workspace_extras(&config, &requirements, folder),
                },
                None,
            )
        }
        Err(err) => {
            let err = shown_codex_error(&err);
            eprintln!(
                "[Codex Native] Could not read Codex's config for this folder ({err}); starting read-only."
            );
            (
                KeepDefaultPick {
                    sandbox: keep_default::CodexOwnSandbox::ReadOnly,
                    workspace: crate::agents::CodexWorkspaceExtras::default(),
                },
                Some(err),
            )
        }
    }
}

/// The folders a chat on `ghostex-keep` holds in place, with the folders looked at for that: one
/// command run on the extended profile (`parent`) itself, in Codex's own sandbox
/// (`keep_default::keep_profile_held` says why).
fn read_keep_held(
    transport: &CodexTransport,
    cwd: &str,
    parent: &str,
    deny_paths: &[String],
) -> Result<(Vec<String>, Vec<std::path::PathBuf>), KeepUnheld> {
    // `/bin/sh` and its own words only, with a fixed environment: the profile this runs on has no
    // deny list yet, so nothing the chat could have left behind may run here.
    let answer = transport
        .call(
            "command/exec",
            json!({
                "command": ["/bin/sh", "-c", keep_default::KEEP_MOUNTS_SCRIPT],
                "cwd": cwd,
                "permissionProfile": parent,
                "timeoutMs": 10_000,
                "env": {
                    "PATH": "/usr/bin:/bin",
                    "LD_PRELOAD": "",
                    "LD_LIBRARY_PATH": "",
                    "ENV": "",
                    "BASH_ENV": "",
                },
            }),
            CODEX_RPC_TIMEOUT,
        )
        .map_err(|err| KeepUnheld::Unread(shown_codex_error(&err)))?;
    keep_default::keep_profile_held(
        answer
            .get("stdout")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        std::path::Path::new(cwd),
        crate::accounts::launch::home().ok().as_deref(),
        deny_paths,
    )
    .map_err(|reason| {
        KeepUnheld::Unfit(format!(
            "The Codex profile {parent} was not used for this chat: {reason}."
        ))
    })
}

/// Why the folders of a chat on `ghostex-keep` are not known.
enum KeepUnheld {
    /// Codex ran no command on the profile: the thread's own answer decides what follows.
    Unread(String),
    /// The profile cannot be run with the deny list in force: the chat starts read-only. Holds
    /// the sentence the card's Details show.
    Unfit(String),
}

/// What a Keep default chat reads from Codex's own config for its folder: the sandbox, and what
/// `[sandbox_workspace_write]` adds when that is the workspace level.
#[derive(Clone, PartialEq, Eq)]
struct KeepDefaultPick {
    sandbox: keep_default::CodexOwnSandbox,
    workspace: crate::agents::CodexWorkspaceExtras,
}

/// Codex's error text as a card or the host's terminal may show it: its first line, without
/// words that hold a secret.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security reviews of PR #890 (finding 3) and PR #893 (finding 5): Codex's error for a config it cannot read quotes the file. A parse error quotes the whole line on its second line; a wrong type or an unknown choice puts the value on the first (`invalid type: string "sk-..."`). The text reached the "Chat started read-only" card, the failed-start card and the host's terminal as it came. All three now show the first line only, passed through the filter every other reason shown in the chat goes through.
fn shown_codex_error(error: &str) -> String {
    if let Some(reason) = recovery::policy_message(error) {
        return reason.to_string();
    }
    crate::session_chat_send_failure::displayable_reason(
        error.split(['\n', '\r']).next().unwrap_or_default(),
    )
}

/// How many times in a row the app-server may start again before one turn.
const MAX_SETTLE_RESTARTS: usize = 3;

/// [`restart_codex_process`] until the sandbox Codex asks for stops moving.
///
/// CDXC:AgentSandbox 2026-11-30 WHY:
/// Security review of PR #877, finding 4: a restart reads Codex's config, opens the thread and reads the config again, and that second read can change the answer once more (after a first read that failed and so started read-only: the reload opens on workspace-write, Codex then trusts the folder, and a project layer saying read-only turns on). The turn went ahead after one restart, so that one turn ran on the wider profile. A turn now starts only once a restart's own second read agrees with its first; if it still moves after a few restarts the turn is refused with a message, and the next one tries again.
#[allow(clippy::too_many_arguments)]
fn restart_codex_until_settled(
    proc_opt: &mut Option<CodexProcess>,
    cfg: &CodexSpawnConfig,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
) -> Result<(), String> {
    for _ in 0..MAX_SETTLE_RESTARTS {
        restart_codex_process(
            proc_opt,
            cfg,
            state,
            activity,
            child_pid,
            active_transport,
            process_gen,
            OpenReason::Continue,
        )?;
        if !state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .pending_profile_reload
        {
            return Ok(());
        }
    }
    Err("Codex's sandbox setting for this folder kept changing while the chat restarted, so the message was not sent. Send it again, or pick a level under Mode in the model list.".to_string())
}

/// Build `(approvalPolicy, approvalsReviewer, sandboxPolicy)` for Codex `turn/start` matching
/// Ghostex's four approval levels (plus `--read-only` threads when at `Ask`).
fn codex_turn_policies(
    level: AcpApprovalLevel,
    read_only: bool,
    writable_roots: &[PathBuf],
) -> (Value, &'static str, Value) {
    let roots: Vec<String> = writable_roots
        .iter()
        .map(|p| p.to_string_lossy().to_string())
        .collect();
    match level {
        AcpApprovalLevel::Ask if read_only => {
            (json!("untrusted"), "user", json!({ "type": "readOnly" }))
        }
        // In Ask, keep `workspaceWrite` + `approvalPolicy: "untrusted"` so Codex proposes file
        // edits via `apply_patch` (sending `item/fileChange/requestApproval`) and shell commands
        // via `item/commandExecution/requestApproval` for Ghostex's user approval gate, rather
        // than rejecting writes in `readOnly` mode (which stays reserved for `--read-only` threads).
        AcpApprovalLevel::Ask => (
            json!("untrusted"),
            "user",
            json!({ "type": "workspaceWrite", "writableRoots": roots }),
        ),
        // In Auto-edits, keep approvalPolicy = "untrusted" so Codex asks `driver_codex` for both
        // file changes and shell commands; `driver_codex` evaluates them via `acp/approval.rs`,
        // auto-approving workspace-contained edits with one-time `"accept"` and asking the user
        // for commands and outside-workspace edits.
        AcpApprovalLevel::AutoEdits => (
            json!("untrusted"),
            "user",
            json!({ "type": "workspaceWrite", "writableRoots": roots }),
        ),
        AcpApprovalLevel::Auto => (
            json!("on-request"),
            "auto_review",
            json!({ "type": "workspaceWrite", "writableRoots": roots }),
        ),
        // Granular policy with `mcp_elicitations: true` (never `"never"`, which silently rejects
        // elicitation prompts before the user sees them).
        AcpApprovalLevel::FullAccess => (
            json!({
                "granular": {
                    "mcp_elicitations": true,
                    "request_permissions": false,
                    "rules": false,
                    "sandbox_approval": false,
                    "skill_approval": false
                }
            }),
            "user",
            json!({ "type": "dangerFullAccess" }),
        ),
    }
}

/// Map the effective `(approvalPolicy, approvalsReviewer, sandbox)` that Codex `thread/start` or
/// `thread/resume` reported back from `~/.codex/config.toml` to Ghostex's approval level.
fn codex_thread_policy_to_approval_level(
    approval_policy: Option<&Value>,
    reviewer: Option<&str>,
    sandbox: Option<&Value>,
) -> AcpApprovalLevel {
    let sandbox_type = sandbox.and_then(|s| s.get("type")).and_then(Value::as_str);
    let is_never = match approval_policy {
        Some(Value::String(s)) => s.trim().eq_ignore_ascii_case("never"),
        Some(Value::Object(map)) => {
            map.get("granular")
                .and_then(Value::as_object)
                .is_some_and(|g| {
                    g.get("sandbox_approval").and_then(Value::as_bool) == Some(false)
                        && g.get("rules").and_then(Value::as_bool) == Some(false)
                        && g.get("request_permissions").and_then(Value::as_bool) == Some(false)
                })
        }
        _ => false,
    };
    let is_auto_reviewer = matches!(
        reviewer.map(str::trim),
        Some("auto_review" | "guardian_subagent")
    );
    if is_never && sandbox_type == Some("dangerFullAccess") {
        AcpApprovalLevel::FullAccess
    } else if is_auto_reviewer || is_never {
        AcpApprovalLevel::Auto
    } else {
        AcpApprovalLevel::Ask
    }
}

fn approval_level_rank(level: AcpApprovalLevel) -> u8 {
    match level {
        AcpApprovalLevel::Ask => 0,
        AcpApprovalLevel::AutoEdits => 1,
        AcpApprovalLevel::Auto => 2,
        AcpApprovalLevel::FullAccess => 3,
    }
}

/// Why a Codex that `account/read` reports signed out did not start. "sign in" makes the host
/// report it as a sign-in failure (`looks_like_auth_error`).
const CODEX_SIGNED_OUT_MESSAGE: &str =
    "Codex isn't signed in on this computer (account/read: no account). Codex needs you to sign in.";

/// Whether Codex says it has no account and needs an OpenAI sign-in. `false` when it can't tell.
fn codex_signed_out(transport: &CodexTransport) -> bool {
    transport
        .call(
            "account/read",
            json!({ "refreshToken": false }),
            CODEX_RPC_TIMEOUT,
        )
        .is_ok_and(|answer| {
            answer.get("account").is_some_and(Value::is_null)
                && answer.get("requiresOpenaiAuth").and_then(Value::as_bool) == Some(true)
        })
}

/// Spawn a fresh `codex app-server --stdio` process, run `initialize`/`initialized`, populate
/// models if needed, and open/resume/fork the thread under the requested profile. Never falls back
/// to a deny-dropping `sandboxPolicy`: a failed resume stops the child and returns `Err`.
#[allow(clippy::too_many_arguments)]
fn spawn_and_init_codex(
    cfg: &CodexSpawnConfig,
    resume_thread_id: Option<&str>,
    fork_session: bool,
    reason: OpenReason,
    approval_level: AcpApprovalLevel,
    use_cli_default: bool,
    read_only: bool,
    profile: Option<&'static str>,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    my_gen: u64,
) -> Result<CodexProcess, String> {
    let mut command = Command::new(&cfg.prog);
    command
        .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
        .envs(cfg.acp_envs.iter().cloned());
    // CDXC:AgentSandbox 2026-11-30 WHY:
    // Security review of PR #896, finding 1: Codex resolves a profile's `":tmpdir"` entry from the `TMPDIR` it runs with, each time it builds a command's sandbox. A `TMPDIR` inside the home folder is a path the chat's own commands can rename or re-link, and one that then led into a denied folder opened it (measured, codex-cli 0.172.0; inside `/tmp` it stayed closed). On Linux a chat on a deny profile therefore starts Codex without `TMPDIR`: the entry names nothing, temporary files go to `/tmp`, and Codex reports `excludeTmpdirEnvVar` true on every shape of the full-access profile, so the reply check compares that flag strictly (`check_thread_reply`).
    let deny_profiles = cfg.deny_profiles();
    if cfg!(target_os = "linux") && deny_profiles.is_some() {
        command.env_remove("TMPDIR");
    }
    let mut child = super::child_lifetime::end_with_host(&mut command)
        .args(&cfg.argv)
        .args(
            deny_profiles
                .is_some()
                .then(|| keep_default::deny_launch_flags(cfg!(target_os = "linux")))
                .into_iter()
                .flatten(),
        )
        .current_dir(&cfg.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            format!(
                "Failed to start `{} {}`: {err}",
                cfg.prog,
                cfg.argv.join(" ")
            )
        })?;
    let mut lifetime =
        super::child_lifetime::ChildLifetime::attach(&child, cfg.record_target.as_ref());
    child_pid.store(child.id(), Ordering::Release);
    state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = child.id();
    let Some(stdin) = child.stdin.take() else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        child_pid.store(0, Ordering::Release);
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        return Err("Codex app-server stdin unavailable.".to_string());
    };
    let Some(stdout) = child.stdout.take() else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        child_pid.store(0, Ordering::Release);
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        return Err("Codex app-server stdout unavailable.".to_string());
    };
    let stderr = child.stderr.take();
    let transport = Arc::new(CodexTransport::new(stdin, &cfg.spool_session_id));
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = Some(transport.clone());

    // The first lines Codex prints on stderr, kept for a start that fails before `initialize`.
    let stderr_head: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    // Closed when Codex's stderr ends, so a start that fails can wait for the last lines.
    let (stderr_done_tx, stderr_done) = mpsc::channel::<()>();
    if let Some(stderr) = stderr {
        let t_err = transport.clone();
        let head = stderr_head.clone();
        thread::spawn(move || {
            let _done = stderr_done_tx;
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    t_err.spool_event(&json!({ "stderr": trimmed }));
                    super::startup_error::record_stderr_head_line(&head, trimmed);
                }
            }
        });
    } else {
        drop(stderr_done_tx);
    }

    spawn_codex_stdout_reader(
        stdout,
        transport.clone(),
        state.clone(),
        activity.clone(),
        process_gen.clone(),
        my_gen,
    );

    if let Err(err) = transport.call(
        "initialize",
        json!({
            "clientInfo": crate::acp::client_info(),
            "capabilities": {
                "experimentalApi": true,
                // Nothing reads the whole-turn diff Codex re-sends after every file change; it
                // only grew the spool. Output deltas stay on: they keep `lastEventAtMs` fresh
                // through long commands.
                "optOutNotificationMethods": ["turn/diff/updated"],
            },
        }),
        CODEX_RPC_TIMEOUT,
    ) {
        // Bump generation before stopping so the reader's `CodexExitGuard` does not mark
        // `child_exited = true` and kill `acp-host` (keeping `fatalError` visible and
        // Switch to Terminal working).
        process_gen.fetch_add(1, Ordering::AcqRel);
        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        let exited = child.try_wait().ok().flatten();
        stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
        // Codex has stopped; its last stderr lines may still be on their way.
        let _ = stderr_done.recv_timeout(Duration::from_secs(2));
        let said = super::startup_error::stderr_head_text(&stderr_head);
        // CDXC:AgentProviders 2026-11-30 WHY:
        // Review of PR #904: every Codex release before 0.136.0 refuses `--stdio` and exits before `initialize`, so the "Codex needs an update" card (keyed on `CODEX_TOO_OLD_TAIL`) was never reached on a real old Codex; those chats showed "Codex couldn't start". Such a start now ends with the too-old message, which only picks the card: the start has already failed. `--stdio` stays on the command line: the host only runs a Codex that takes it (0.136.0 and newer), and the profile check after the thread opens relies on what those releases report.
        if codex_refused_stdio(&said) {
            eprintln!("[Codex Native] This Codex is too old for the chat: {said}");
            return Err(codex_too_old_message("for this chat"));
        }
        return Err(startup_failure_message(&err, exited, &said));
    }
    let _ = transport.notify("initialized", json!({}));

    // CDXC:AgentProviders 2026-11-30 WHY:
    // A signed-out Codex opened its thread and failed only on the first message ("unauthorized"). `account/read` says so at start (`account: null`, `requiresOpenaiAuth: true`), so the chat shows its sign-in card before anything is sent and the message waits for the sign-in (session_chat_agent_sign_in.rs). Only the first start asks: a restart mid-chat keeps today's path. A Codex that can't answer `account/read` starts as before.
    if my_gen == 1 && codex_signed_out(&transport) {
        process_gen.fetch_add(1, Ordering::AcqRel);
        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
        return Err(CODEX_SIGNED_OUT_MESSAGE.to_string());
    }

    let need_models = state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .available_models
        .as_array()
        .is_none_or(Vec::is_empty);
    if need_models {
        // `model/list` is paged: follow `nextCursor` (bounded) so models past the first page
        // reach the picker.
        let mut pages: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..10 {
            let params = match cursor.as_deref() {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let Ok(page) = transport.call("model/list", params, CODEX_RPC_TIMEOUT) else {
                break;
            };
            if let Some(data) = page.get("data").and_then(Value::as_array) {
                pages.extend(data.iter().cloned());
            }
            cursor = page
                .get("nextCursor")
                .and_then(Value::as_str)
                .filter(|c| !c.is_empty())
                .map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        if !pages.is_empty() {
            let data = &pages;
            {
                use ghostex_gx_chat_core::menus::catalog::{
                    is_placeholder_model_label, is_placeholder_model_value,
                };
                let mapped: Vec<Value> = data
                    .iter()
                    .filter_map(|m| {
                        let id = m
                            .get("model")
                            .or_else(|| m.get("id"))
                            .and_then(Value::as_str)
                            .filter(|v| !is_placeholder_model_value(v))?;
                        let raw_name = m
                            .get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or(id);
                        let name = if is_placeholder_model_label(raw_name) {
                            id
                        } else {
                            raw_name
                        };
                        Some(json!({
                            "modelId": id,
                            "name": name,
                            "supportedReasoningEfforts": m.get("supportedReasoningEfforts").cloned().unwrap_or(json!([])),
                            "defaultReasoningEffort": m.get("defaultReasoningEffort").cloned().unwrap_or(Value::Null),
                        }))
                    })
                    .collect();
                state
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .available_models = Value::Array(mapped);
            }
        }
    }

    let (roots, model, dev_instr) = {
        use ghostex_gx_chat_core::menus::catalog::{
            family_and_version, is_placeholder_model_value,
        };
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if resume_thread_id.is_none()
            && s.current_model
                .as_deref()
                .is_none_or(is_placeholder_model_value)
        {
            let avail = s.available_models.as_array();
            let newest_sol = avail.and_then(|models| {
                models
                    .iter()
                    .filter_map(|m| {
                        let id = m.get("modelId").and_then(Value::as_str)?;
                        let name = m.get("name").and_then(Value::as_str).unwrap_or(id);
                        let (fam, ver) =
                            family_and_version(name).or_else(|| family_and_version(id))?;
                        let words: Vec<&str> = fam.split_whitespace().collect();
                        words.contains(&"sol").then_some((id.to_string(), ver))
                    })
                    .max_by(|a, b| a.1.cmp(&b.1))
                    .map(|(id, _)| id)
            });
            let resolved = newest_sol
                .or_else(|| {
                    avail
                        .and_then(|models| models.first())
                        .and_then(|m| m.get("modelId"))
                        .and_then(Value::as_str)
                        .map(str::to_string)
                })
                .or_else(|| {
                    crate::agent_model_catalog::preferred_default_model("codex").map(|(v, _, _)| v)
                });
            if let Some(chosen) = resolved {
                s.current_model = Some(chosen);
            }
        }
        (
            s.writable_roots.clone(),
            s.current_model.clone(),
            s.developer_instructions.clone(),
        )
    };
    let keep_cli_default = use_cli_default && !read_only;
    let deny_mode = state.lock().unwrap_or_else(|p| p.into_inner()).deny_mode;
    // Under Keep default with a deny profile, the profile is the Ghostex one as tight as the
    // sandbox Codex's own config asks for in this folder (driver_codex_keep_default.rs).
    let keep_sandbox = (keep_cli_default && deny_mode != CodexDenyMode::None)
        .then(|| read_codex_own_sandbox(&transport, &cfg.cwd));
    // A read that failed starts the chat read-only, and so does a profile of the user's own that
    // cannot be used (below): the chat says which (driver_codex_notices.rs).
    let mut read_only_start = keep_sandbox
        .as_ref()
        .and_then(|(_, failed)| failed.clone())
        .map(notices::ReadOnlyStart::Unreadable);
    // What Codex's config asks for, as read (compared again once the thread is open), and what
    // the chat runs on, which is read-only when a profile of the user's own cannot be run with
    // the deny list in force.
    let keep_sandbox = keep_sandbox.map(|(pick, _)| pick);
    let mut keep_pick = keep_sandbox.clone();
    let keep_api = deny_mode == CodexDenyMode::GbotApi;
    let keep_deny_paths = deny_profiles
        .as_ref()
        .map_or(&[][..], |profiles| profiles.deny_paths.as_slice());
    // The folders a chat on `ghostex-keep` holds in place, and the folders looked at for that
    // (driver_codex_keep_default.rs, `keep_profile_held`).
    let mut keep_held: Vec<String> = Vec::new();
    let mut keep_candidates: Vec<std::path::PathBuf> = Vec::new();
    let mut keep_unread: Option<String> = None;
    let keep_parent = match keep_sandbox.as_ref().map(|pick| &pick.sandbox) {
        Some(keep_default::CodexOwnSandbox::Custom(parent)) if !keep_api => Some(parent.clone()),
        _ => None,
    };
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.keep_blocked
            .as_ref()
            .is_some_and(|(parent, _)| Some(parent) != keep_parent.as_ref())
        {
            s.keep_blocked = None;
        }
    }
    if let (Some(parent), true) = (keep_parent.as_deref(), cfg!(target_os = "linux")) {
        let blocked = state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .keep_blocked
            .as_ref()
            .map(|(_, sentence)| sentence.clone());
        let read = match blocked {
            Some(sentence) => Err(KeepUnheld::Unfit(sentence)),
            None => read_keep_held(&transport, &cfg.cwd, parent, keep_deny_paths),
        };
        match read {
            Ok((held, candidates)) => {
                keep_held = held;
                keep_candidates = candidates;
            }
            // Codex ran no command on the profile. A profile Codex cannot load fails the open
            // below as it does in Codex, and a thread that comes back read-only needs nothing
            // held; any other answer starts the chat again read-only.
            Err(KeepUnheld::Unread(why)) => keep_unread = Some(why),
            Err(KeepUnheld::Unfit(sentence)) => {
                eprintln!("[Codex Native] The chat starts read-only. {sentence}");
                read_only_start = Some(notices::ReadOnlyStart::ProfileNotUsed(sentence));
                if let Some(pick) = keep_pick.as_mut() {
                    pick.sandbox = keep_default::CodexOwnSandbox::ReadOnly;
                }
            }
        }
    }
    state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .notices
        .set_read_only_start(read_only_start, &now_iso_rfc3339());
    // The profile the thread opens on, and its table when it is not one of the written ones: a
    // Keep default chat whose own Codex setting is a profile of the user's, or the workspace level
    // with what the user's `[sandbox_workspace_write]` adds (`codex_workspace_extras`).
    let mut keep_workspace_roots: Option<crate::agents::CodexProfileRoots> = None;
    let (effective_profile, own_table) = match keep_pick.as_ref() {
        Some(pick) => {
            let (plain, mut table) = keep_default::keep_default_thread_config(
                &pick.sandbox,
                keep_api,
                keep_deny_paths,
                &keep_held,
            );
            if plain == "ghostex-ws" && pick.workspace != Default::default() {
                let roots = crate::agents::codex_workspace_roots_with(
                    Some(&cfg.cwd),
                    keep_deny_paths,
                    cfg!(target_os = "linux"),
                    &pick.workspace,
                );
                table = crate::agents::codex_profile_table(
                    &crate::agents::codex_workspace_profile(&roots, keep_deny_paths, true),
                );
                keep_workspace_roots = Some(roots);
            }
            (Some(plain), table)
        }
        None => (profile, None),
    };
    let profile_table = match effective_profile {
        Some(plain) => {
            let table = own_table.or_else(|| {
                deny_profiles
                    .as_ref()
                    .and_then(|profiles| profiles.table(plain))
            });
            let Some(table) = table else {
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
                stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
                return Err(format!(
                    "Ghostex could not write the sandbox profile {plain} for this chat, so it was not started."
                ));
            };
            Some((plain, table))
        }
        None => None,
    };
    // Every request that opens a thread defines the profile under a name made for that request
    // alone (`keep_default::thread_profile_config`): the retry after an unarchive and the new
    // thread after a resume that found no saved one each get their own. The thread runs on the
    // name of the last request sent, the one that was answered.
    let skip_project_doc = crate::coordinators::launched_as_v2_coordinator();
    let sent_profile_name: std::cell::RefCell<Option<String>> = std::cell::RefCell::new(None);
    let thread_config = || -> Option<Value> {
        let mut config = if let Some((plain, table)) = profile_table.as_ref() {
            let name = keep_default::profile_name(plain, &keep_default::fresh_profile_suffix());
            let cfg = keep_default::thread_profile_config(&name, table.clone());
            *sent_profile_name.borrow_mut() = Some(name);
            cfg
        } else if skip_project_doc {
            json!({})
        } else {
            return None;
        };
        if skip_project_doc {
            if let Some(obj) = config.as_object_mut() {
                obj.insert("project_doc_max_bytes".to_string(), json!(0));
            }
        }
        Some(config)
    };
    let (init_approval, init_reviewer, _) = codex_turn_policies(approval_level, read_only, &roots);
    let init_sandbox_mode = match approval_level {
        AcpApprovalLevel::FullAccess => "danger-full-access",
        AcpApprovalLevel::Ask if read_only => "read-only",
        AcpApprovalLevel::Ask | AcpApprovalLevel::AutoEdits | AcpApprovalLevel::Auto => {
            "workspace-write"
        }
    };

    // Every thread this start opens or resumes also carries the session's standing role.
    let thread_instr = standing_role::thread_instructions(dev_instr.as_deref());
    let open_fresh_thread = || -> Result<Value, String> {
        let mut start_params = Map::new();
        start_params.insert("cwd".to_string(), json!(cfg.cwd));
        if !keep_cli_default {
            start_params.insert("approvalPolicy".to_string(), init_approval.clone());
            start_params.insert("approvalsReviewer".to_string(), json!(init_reviewer));
        }
        if let Some(config) = thread_config() {
            start_params.insert("config".to_string(), config);
        } else if !keep_cli_default {
            start_params.insert("sandbox".to_string(), json!(init_sandbox_mode));
        }
        if let Some(m) = model
            .as_deref()
            .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(s))
        {
            start_params.insert("model".to_string(), json!(m));
        }
        if let Some(instr) = thread_instr.as_deref() {
            start_params.insert("developerInstructions".to_string(), json!(instr));
        }
        transport.call(
            "thread/start",
            Value::Object(start_params),
            CODEX_RPC_TIMEOUT,
        )
    };

    let thread_res =
        if let Some(resume_id) = resume_thread_id.map(str::trim).filter(|s| !s.is_empty()) {
            let method = if fork_session {
                "thread/fork"
            } else {
                "thread/resume"
            };
            let resume_params = || -> Value {
                let mut req_params = Map::new();
                req_params.insert("threadId".to_string(), json!(resume_id));
                // Resume may apply the model without a thread/settings/updated event.
                if !fork_session {
                    if let Some(m) = model.as_deref().filter(|m| {
                        !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                    }) {
                        req_params.insert("model".to_string(), json!(m));
                    }
                }
                req_params.insert("cwd".to_string(), json!(cfg.cwd));
                // We never read `thread.turns` from this reply (the transcript comes from the rollout
                // file), and full-history hydration can make a long thread miss `CODEX_RPC_TIMEOUT`.
                req_params.insert("excludeTurns".to_string(), json!(true));
                if !keep_cli_default {
                    req_params.insert("approvalPolicy".to_string(), init_approval.clone());
                    req_params.insert("approvalsReviewer".to_string(), json!(init_reviewer));
                }
                if let Some(config) = thread_config() {
                    req_params.insert("config".to_string(), config);
                } else if !keep_cli_default {
                    req_params.insert("sandbox".to_string(), json!(init_sandbox_mode));
                }
                if let Some(instr) = thread_instr.as_deref() {
                    req_params.insert("developerInstructions".to_string(), json!(instr));
                }
                Value::Object(req_params)
            };
            let first = match transport.call(method, resume_params(), CODEX_RPC_TIMEOUT) {
                Err(err)
                    if matches!(reason, OpenReason::Continue)
                        && codex_thread_is_archived_error(&err) =>
                {
                    match transport.call(
                        "thread/unarchive",
                        json!({ "threadId": resume_id }),
                        CODEX_RPC_TIMEOUT,
                    ) {
                        Ok(reply)
                            if reply.pointer("/thread/id").and_then(Value::as_str)
                                == Some(resume_id) =>
                        {
                            transport.call(method, resume_params(), CODEX_RPC_TIMEOUT)
                        }
                        _ => Err(err),
                    }
                }
                other => other,
            };
            match first {
            Ok(res)
                if !fork_session
                    && res.pointer("/thread/id").and_then(Value::as_str) != Some(resume_id) =>
            {
                Err(
                    "Codex did not return the requested conversation. Your message was not sent."
                        .to_string(),
                )
            }
            other => other,
        }
        } else {
            open_fresh_thread()
        };

    let thread_res = match thread_res {
        Ok(res) => res,
        Err(err) => {
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
            stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
            return Err(format!(
                "Codex thread open/resume failed: {}",
                shown_codex_error(&err)
            ));
        }
    };

    let live_profile_name = sent_profile_name.into_inner();
    // CDXC:AgentSandbox 2026-11-30 WHY:
    // Review of PR #904: the reply's sandbox shape alone does not say which profile the thread runs on (a `readOnly` reply fits every profile, and the denied folders are not in it). So the reply's `activePermissionProfile.id` must be the name of the answered request, the profile the request defined. Every release from 0.136.0 reports it on `thread/start`, `thread/resume` and `thread/fork` (measured on 0.136.0 to 0.172.0; a resume in a fresh app-server reports the new request's name), and only those take `--stdio`, so a reply without it is not an old Codex: it is a Codex that opened the thread on its own sandbox instead, which an administrator's limit does (`allowed_sandbox_modes = ["read-only"]` makes 0.140.0 to 0.172.0 open a writable profile's thread plain read-only and name no profile). Both a missing and a different name are refused; a missing one says the computer's Codex settings do not allow the level, without Update Codex, which cannot help.
    if let Some(name) = live_profile_name.as_deref() {
        let refusal = match thread_res
            .pointer("/activePermissionProfile/id")
            .and_then(Value::as_str)
        {
            Some(reported) if reported == name => None,
            Some(reported) => {
                eprintln!(
                    "[Codex Native] The thread was refused: it runs on the profile {reported}, not on {name}, the one its request defined."
                );
                Some(
                    "Codex opened this chat on a different sandbox profile than the one Ghostex asked for, so it was not started. A config file may be choosing the profile: check the .codex/config.toml files in this folder, then try again.".to_string(),
                )
            }
            None => {
                eprintln!(
                    "[Codex Native] The thread was refused: Codex did not open it on the profile {name}; it named no profile (a managed limit such as allowed_sandbox_modes does this). Codex reported: {}",
                    thread_res
                        .get("sandbox")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "no sandbox".to_string())
                );
                // Every level a Native chat can pick is writable, so the way that works is a chat
                // on Keep default, which follows Codex's own settings (measured under
                // `allowed_sandbox_modes = ["read-only"]`: it starts read-only).
                Some(if keep_sandbox.is_some() {
                    "Codex's settings on this computer don't allow the access this folder's Codex config asks for, so the chat was not started. Ask whoever manages Codex here, then try again.".to_string()
                } else {
                    "Codex's settings on this computer don't allow this level, so the chat was not started. Start a new chat on Keep default instead.".to_string()
                })
            }
        };
        if let Some(refusal) = refusal {
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
            stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
            return Err(refusal);
        }
    }

    // A thread on `ghostex-keep`: the folders it was asked to hold must be in force, and its other
    // writable folders must be ones that stay where they are (`keep_default::keep_reply_roots`).
    let mut keep_block_now: Option<(String, String)> = None;
    if let (Some(keep_default::KEEP_CUSTOM_PROFILE), Some(parent), true) = (
        effective_profile,
        keep_parent.as_deref(),
        cfg!(target_os = "linux"),
    ) {
        let read_only =
            thread_res.pointer("/sandbox/type").and_then(Value::as_str) == Some("readOnly");
        let roots = match keep_unread.as_ref() {
            Some(_) if read_only => keep_default::KeepReplyRoots::AsAsked,
            Some(why) => keep_default::KeepReplyRoots::ReadOnly(format!(
                "Ghostex could not read which folders the Codex profile {parent} lets commands write ({why})."
            )),
            None => match keep_default::keep_reply_roots(&thread_res, &keep_held, &keep_candidates) {
                keep_default::KeepReplyRoots::ReadOnly(reason) => {
                    keep_default::KeepReplyRoots::ReadOnly(format!(
                        "The Codex profile {parent} cannot be run with your secret folders kept closed: {reason}."
                    ))
                }
                other => other,
            },
        };
        match roots {
            keep_default::KeepReplyRoots::AsAsked => {}
            keep_default::KeepReplyRoots::NotApplied(what) => {
                eprintln!(
                    "[Codex Native] The thread opened on ghostex-keep was refused ({what}); Codex reported: {}",
                    thread_res
                        .get("sandbox")
                        .map(Value::to_string)
                        .unwrap_or_else(|| "none".to_string())
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
                stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
                return Err(format!(
                    "Codex opened this chat without a folder Ghostex asked it to keep in place ({what}), so it was not started. Try again."
                ));
            }
            keep_default::KeepReplyRoots::ReadOnly(sentence) => {
                eprintln!("[Codex Native] The chat starts again read-only: {sentence}");
                keep_block_now = Some((parent.to_string(), sentence));
            }
        }
    }

    // The thread must show exactly what the profile it was opened on gives (`check_thread_reply`):
    // a config file that adds to that profile is refused here.
    if let Some(plain) = effective_profile {
        let shown = || {
            thread_res
                .get("sandbox")
                .map(Value::to_string)
                .unwrap_or_else(|| "none".to_string())
        };
        let no_roots = crate::agents::CodexProfileRoots::default();
        let roots = keep_workspace_roots
            .as_ref()
            .filter(|_| plain == "ghostex-ws")
            .or_else(|| {
                deny_profiles
                    .iter()
                    .flat_map(|profiles| profiles.roots.iter())
                    .find(|(name, _)| *name == plain)
                    .map(|(_, roots)| roots)
            })
            .unwrap_or(&no_roots);
        match keep_default::check_thread_reply(
            plain,
            &thread_res,
            roots,
            crate::accounts::launch::home().ok().as_deref(),
        ) {
            keep_default::ThreadReplyCheck::AsAsked => {}
            keep_default::ThreadReplyCheck::NotChecked(why) => {
                eprintln!(
                    "[Codex Native] The thread's sandbox was not compared with {plain} ({why}); Codex reported: {}",
                    shown()
                );
            }
            keep_default::ThreadReplyCheck::Wider(extra) => {
                eprintln!(
                    "[Codex Native] The thread opened on {plain} was refused ({extra}); Codex reported: {}",
                    shown()
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
                stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
                return Err(format!(
                    "Codex opened this chat with more access than Ghostex asked for ({extra}), so it was not started. A config file may be adding to Ghostex's sandbox profile: check the .codex/config.toml files in this folder, then try again."
                ));
            }
        }
    }
    // The second look: no config file may hold a table under the name the thread was opened on
    // (`keep_default::profile_named_in_files`).
    if let Some(name) = live_profile_name.as_deref() {
        match transport.call_with_code(
            "config/read",
            json!({ "cwd": cfg.cwd, "includeLayers": false }),
            CODEX_RPC_TIMEOUT,
        ) {
            Ok(config) => {
                if let Some(keys) = keep_default::profile_named_in_files(&config, name) {
                    eprintln!(
                        "[Codex Native] The thread was refused: Codex's config files add to its sandbox profile ({keys})."
                    );
                    process_gen.fetch_add(1, Ordering::AcqRel);
                    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                    state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
                    stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
                    return Err(
                        "A Codex config file adds to the sandbox profile Ghostex wrote for this chat, so it was not started. Check the .codex/config.toml files in this folder and in your home folder, then try again.".to_string(),
                    );
                }
            }
            // No answer is no look, so the thread is not used either way. A Codex that does not
            // know the request is an old one, and the card says so
            // (`startup_error::CODEX_TOO_OLD_TAIL`).
            Err(err) if codex_lacks_method(&err, "config/read") => {
                eprintln!(
                    "[Codex Native] The thread was refused: this Codex has no config/read, so its config files could not be compared with the thread's sandbox profile."
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
                stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
                return Err(codex_too_old_message(
                    "for Ghostex to check this chat's sandbox settings",
                ));
            }
            // With the default Codex was started on, the config that just opened a thread reads
            // again, so any other failure is not an ordinary one.
            Err(err) => {
                let err = shown_codex_error(&err.message);
                eprintln!(
                    "[Codex Native] The thread was refused: Codex's config files could not be compared with its sandbox profile ({err})."
                );
                process_gen.fetch_add(1, Ordering::AcqRel);
                *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
                stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
                return Err(format!(
                    "Ghostex could not check Codex's config files against this chat's sandbox profile ({err}), so it was not started. Try again."
                ));
            }
        }
    }

    let thread_id = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let tid = thread_res
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| {
                if fork_session {
                    None
                } else {
                    resume_thread_id.map(str::to_string)
                }
            });
        s.unprompted = resume_thread_id.is_none();
        s.thread_id = tid.clone();
        s.thread_path = thread_res
            .pointer("/thread/path")
            .and_then(Value::as_str)
            .map(str::to_string);
        if let Some(actual) = thread_res
            .get("model")
            .and_then(Value::as_str)
            .filter(|m| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m))
        {
            if s.current_model
                .as_deref()
                .is_none_or(ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value)
                || (!fork_session
                    && resume_thread_id.is_some()
                    && thread_res.pointer("/thread/id").and_then(Value::as_str) == resume_thread_id)
            {
                s.current_model = Some(actual.to_string());
            }
        }
        if s.current_effort.is_none() {
            s.current_effort = thread_res
                .get("reasoningEffort")
                .and_then(Value::as_str)
                .filter(|e| !e.trim().is_empty())
                .map(str::to_string)
                .or_else(|| {
                    let cur = s.current_model.as_deref()?;
                    s.available_models.as_array()?.iter().find_map(|m| {
                        (m.get("modelId").and_then(Value::as_str) == Some(cur))
                            .then(|| m.get("defaultReasoningEffort").and_then(Value::as_str))
                            .flatten()
                            .filter(|e| !e.trim().is_empty())
                            .map(str::to_string)
                    })
                })
                .or_else(|| {
                    crate::agent_model_catalog::resolve_acp_model(
                        "codex",
                        s.current_model.as_deref(),
                        None,
                        s.available_models.as_array().map(Vec::as_slice),
                    )
                    .and_then(|(_, _, effort)| effort)
                });
        }
        s.turn_options.thread_service_tier = thread_res
            .get("serviceTier")
            .and_then(Value::as_str)
            .map(str::to_string);
        if keep_cli_default {
            s.approval_level = codex_thread_policy_to_approval_level(
                thread_res.get("approvalPolicy"),
                thread_res.get("approvalsReviewer").and_then(Value::as_str),
                thread_res.get("sandbox"),
            );
        }
        s.active_profile = effective_profile;
        s.pending_profile_reload = false;
        s.fatal_error = None;
        s.child_exited = false;
        tid
    };

    // Opening a thread can make Codex trust the folder, which turns its project config on. If
    // that changed the sandbox Codex asks for, the app-server starts again on the matching profile
    // before the next turn runs (`pending_profile_reload`), so no turn runs on the earlier one.
    if let Some(before) = keep_sandbox.as_ref() {
        if &read_codex_own_sandbox(&transport, &cfg.cwd).0 != before {
            state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .pending_profile_reload = true;
        }
    }
    // A profile of the user's own that cannot be run with the deny list in force: the chat starts
    // again read-only before a turn runs (`keep_blocked`).
    if let Some(blocked) = keep_block_now {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.keep_blocked = Some(blocked);
        s.pending_profile_reload = true;
    }

    if fork_session && thread_id.is_none() {
        process_gen.fetch_add(1, Ordering::AcqRel);
        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        stop_codex_gracefully(&transport, &mut child, &mut lifetime, child_pid);
        return Err("Codex thread/fork did not return a forked thread id.".to_string());
    }

    Ok(CodexProcess {
        child,
        lifetime,
        transport,
    })
}

/// Wait briefly if `turn/start` is still in flight so `active_turn_id` can arrive, then cancel
/// any pending approvals, send `turn/interrupt`, and wait within a single shared budget for
/// `turn/completed`.
fn interrupt_active_codex_turn(proc_opt: &Option<CodexProcess>, state: &Arc<Mutex<CodexState>>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let id_wait_until = (Instant::now() + Duration::from_secs(1)).min(deadline);
    while Instant::now() < id_wait_until {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        if !s.working || s.active_turn_id.is_some() || !s.awaiting_turn_start {
            break;
        }
        drop(s);
        thread::sleep(Duration::from_millis(25));
    }
    if let Some(proc) = proc_opt.as_ref() {
        cancel_all_pending_codex(&proc.transport, state);
        let (tid_opt, turn_id_opt, still_working) = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if s.working {
                s.last_turn_interrupted = true;
                if s.recovery.take().is_some_and(|r| r.waiting()) {
                    s.working = false;
                    s.clear_live_turn_output();
                }
            }
            (s.thread_id.clone(), s.active_turn_id.clone(), s.working)
        };
        if still_working {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let interrupted_ok = if let (Some(tid_int), Some(turn_id)) = (tid_opt, turn_id_opt) {
                if let Err(err) = proc.transport.call(
                    "turn/interrupt",
                    json!({ "threadId": tid_int, "turnId": turn_id }),
                    remaining.min(Duration::from_secs(3)),
                ) {
                    eprintln!("[Codex Native] Warning: turn/interrupt failed: {err}");
                    false
                } else {
                    true
                }
            } else {
                false
            };
            // Even when `turn/interrupt` returns an error (for example because the turn finished
            // just before the RPC arrived), wait briefly for `turn/completed` to clear `working`
            // before forcing a process restart.
            let wait_until = if interrupted_ok {
                deadline
            } else {
                (Instant::now() + Duration::from_millis(400)).min(deadline)
            };
            while Instant::now() < wait_until {
                if !state.lock().unwrap_or_else(|p| p.into_inner()).working {
                    break;
                }
                thread::sleep(Duration::from_millis(25));
            }
        }
    }
}

/// Stop the current `codex app-server` (if running) under a new generation and restart + resume
/// the thread with the current server-generated approval level and deny profile. Fails closed: if
/// restarting/resuming fails, `*proc_opt` stays `None` and `s.fatal_error` records the error so
/// the session errors visibly rather than running under a looser profile.
#[allow(clippy::too_many_arguments)]
fn restart_codex_process(
    proc_opt: &mut Option<CodexProcess>,
    cfg: &CodexSpawnConfig,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    reason: OpenReason,
) -> Result<(), String> {
    let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
    if let Some(mut old) = proc_opt.take() {
        cancel_all_pending_codex(&old.transport, state);
        stop_codex_gracefully(&old.transport, &mut old.child, &mut old.lifetime, child_pid);
    }
    let (resume_id, level, use_cli_default, read_only, next_profile) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.working = false;
        s.compacting = false;
        s.compacting_started_at = None;
        s.child_pid = 0;
        s.recovery = None;
        s.child_exited = false;
        s.fatal_error = None;
        s.last_error = None;
        s.last_turn_stop_error = None;
        s.awaiting_turn_start = false;
        s.active_turn_id = None;
        s.file_change_items.clear();
        s.pending_requests.clear();
        s.clear_live_turn_output();
        let prof = desired_codex_profile(s.deny_mode, s.approval_level, s.read_only);
        (
            s.thread_id.clone().filter(|_| !s.unprompted),
            s.approval_level,
            s.use_cli_default,
            s.read_only,
            prof,
        )
    };
    match spawn_and_init_codex(
        cfg,
        resume_id.as_deref(),
        false,
        reason,
        level,
        use_cli_default,
        read_only,
        next_profile,
        state,
        activity,
        child_pid,
        active_transport,
        process_gen,
        new_gen,
    ) {
        Ok(next_proc) => {
            *proc_opt = Some(next_proc);
            activity.sync();
            Ok(())
        }
        Err(err) => {
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.fatal_error = Some(err.clone());
                s.working = false;
            }
            activity.sync();
            Err(err)
        }
    }
}

/// Apply a new approval level on Codex deterministically:
/// 1. Mid-turn upgrade: record the new level and defer any profile change (`pending_profile_reload`)
///    to the next turn boundary without disrupting the running turn.
/// 2. Mid-turn downgrade: wait briefly if `awaiting_turn_start`, cancel pending approvals, interrupt
///    the running turn (`turn/interrupt`), and wait up to 5s for `turn/completed`. Fail closed: if
///    the turn does not end in time (or `turn/interrupt` fails / no turn ID arrived), immediately
///    stop the `app-server` process so the stronger policy cannot keep running.
/// 3. Idle (or after stopping `app-server`): if the server-generated deny profile changed or the
///    process was stopped, restart `app-server` and resume the thread under the new profile. Never
///    falls back to a deny-dropping `sandboxPolicy`; returns `Err` visibly on failure.
#[allow(clippy::too_many_arguments)]
fn apply_codex_approval_level(
    proc_opt: &mut Option<CodexProcess>,
    cfg: &CodexSpawnConfig,
    state: &Arc<Mutex<CodexState>>,
    activity: &CodexActivityReporter,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<CodexTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    desired: AcpApprovalLevel,
) -> Result<(), String> {
    let (
        prev_level,
        prev_use_cli_default,
        effective_read_only,
        deny_mode,
        prev_profile,
        is_working,
    ) = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        let next_ro = if desired != AcpApprovalLevel::Ask {
            false
        } else {
            s.read_only
        };
        (
            s.approval_level,
            s.use_cli_default,
            next_ro,
            s.deny_mode,
            s.active_profile,
            s.working,
        )
    };
    let is_downgrade = approval_level_rank(desired) < approval_level_rank(prev_level)
        || (prev_use_cli_default && desired == AcpApprovalLevel::Ask);
    let next_profile = desired_codex_profile(deny_mode, desired, effective_read_only);

    if is_working && !is_downgrade {
        // Mid-turn upgrade: keep the running turn undisturbed and reload the profile cleanly at
        // the next turn boundary.
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.approval_level = desired;
        s.use_cli_default = false;
        s.read_only = effective_read_only;
        if next_profile != prev_profile {
            s.pending_profile_reload = true;
        }
        return Ok(());
    }

    let mut must_restart = false;
    if is_working && is_downgrade {
        interrupt_active_codex_turn(proc_opt, state);

        // Fail closed: if the stronger turn is still running after interrupt/wait, immediately
        // stop the app-server process so it cannot execute anything further under the stronger level.
        if state.lock().unwrap_or_else(|p| p.into_inner()).working {
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            if let Some(mut old) = proc_opt.take() {
                cancel_all_pending_codex(&old.transport, state);
                stop_codex_gracefully(&old.transport, &mut old.child, &mut old.lifetime, child_pid);
            }
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.working = false;
            s.child_pid = 0;
            s.active_turn_id = None;
            s.awaiting_turn_start = false;
            s.file_change_items.clear();
            s.clear_live_turn_output();
            drop(s);
            must_restart = true;
        }
        activity.sync();
    }

    let need_reload = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.approval_level = desired;
        s.use_cli_default = false;
        s.read_only = effective_read_only;
        // Reconnecting clients can resend a preference before there is a writer.
        must_restart
            || (proc_opt.is_some() && (next_profile != s.active_profile || s.fatal_error.is_some()))
    };

    if need_reload {
        restart_codex_process(
            proc_opt,
            cfg,
            state,
            activity,
            child_pid,
            active_transport,
            process_gen,
            OpenReason::Maintenance,
        )?;
    }
    Ok(())
}

/// Extract every mutated path (including `kind.move_path` / `kind.movePath`) from a Codex
/// `fileChange` `changes` payload. Never falls back to `grantRoot`, so `grantRoot` can never mask
/// the actual changed file paths during `Auto-edits` evaluation.
/// What a file-change approval's card shows: every file the edit changes, one a line.
///
/// CDXC:NativeApprovals 2026-11-30 DECISION:
/// User (Q294, "List every file"): "Codex edit cards list every file the edit changes." The card named only the first file of a patch, so a person, and Autopilot, which judges an edit by the paths its card names (server/src/server/autopilot_write_reach.rs), saw `src/a.rs` on a patch that also changed a file outside the project.
fn codex_file_change_summary(locations: &[Value], reason: Option<&str>) -> String {
    let paths: Vec<&str> = locations
        .iter()
        .filter_map(|location| location.get("path").and_then(Value::as_str))
        .collect();
    if paths.is_empty() {
        // No file is named: the reason is the agent's own words, shown as words, so nothing
        // reads them as the file the edit changes (server/autopilot_write_reach.rs).
        match reason.map(str::trim).filter(|reason| !reason.is_empty()) {
            Some(reason) => format!("File changes: {reason}"),
            None => "file changes".to_string(),
        }
    } else {
        paths.join("\n")
    }
}

fn extract_codex_change_locations(changes: &Value) -> Vec<Value> {
    let mut locations = Vec::new();
    let push_path = |locs: &mut Vec<Value>, raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && !locs
                .iter()
                .any(|l| l.get("path").and_then(Value::as_str) == Some(trimmed))
        {
            locs.push(json!({ "path": trimmed }));
        }
    };
    if let Some(arr) = changes.as_array() {
        for c in arr {
            if let Some(path) = c
                .get("path")
                .or_else(|| c.get("filePath"))
                .and_then(Value::as_str)
            {
                push_path(&mut locations, path);
            }
            if let Some(kind_obj) = c.get("kind").and_then(Value::as_object) {
                for move_key in ["move_path", "movePath"] {
                    if let Some(mp) = kind_obj.get(move_key).and_then(Value::as_str) {
                        push_path(&mut locations, mp);
                    }
                }
            }
            for move_key in ["move_path", "movePath"] {
                if let Some(mp) = c.get(move_key).and_then(Value::as_str) {
                    push_path(&mut locations, mp);
                }
            }
        }
    } else if let Some(obj) = changes.as_object() {
        for (key, val) in obj {
            push_path(&mut locations, key);
            if let Some(kind_obj) = val.get("kind").and_then(Value::as_object) {
                for move_key in ["move_path", "movePath"] {
                    if let Some(mp) = kind_obj.get(move_key).and_then(Value::as_str) {
                        push_path(&mut locations, mp);
                    }
                }
            }
            for move_key in ["move_path", "movePath"] {
                if let Some(mp) = val.get(move_key).and_then(Value::as_str) {
                    push_path(&mut locations, mp);
                }
            }
        }
    }
    locations
}

// CDXC:NativeApprovals 2026-12-20 DECISION:
// Q2068: Skip permissions accepts Codex tool approvals automatically. Keep real
// questions and sign-ins, and leave the connector gateway's own rules in force.
// Codex reserves this marker for its own approvals. Match the empty form too,
// since a form we cannot render is not necessarily a request for permission.
fn skip_codex_mcp_approval(state: &CodexState, params: &Value) -> bool {
    state.approval_level == AcpApprovalLevel::FullAccess
        && !state.use_cli_default
        && !state.read_only
        && params["mode"] == "form"
        && params["_meta"]["codex_approval_kind"] == "mcp_tool_call"
        && params["_meta"]["codex_requires_user_input"] != true
        && params["_meta"]["tool_name"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
        && params["url"].is_null()
        && params["requestedSchema"] == json!({"type": "object", "properties": {}})
}

/// Build Ghostex question items for a Codex `mcpServer/elicitation/request` (`mode`: `"form"`,
/// `"openai/form"`, or `"openaiForm"`), returning `(fields, questions)` while preserving exact
/// wire values (`const` / `enum`) separate from display labels (`title` / `enumNames`) and
/// handling `type: "array"` multi-select enums.
fn build_mcp_elicitation_questions(params: &Value) -> (Vec<McpElicitationField>, Vec<Value>) {
    let mut fields = Vec::new();
    let mut questions = Vec::new();
    let message = params
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("MCP server requests input");
    let mode = params.get("mode").and_then(Value::as_str).unwrap_or("");
    if !matches!(mode, "form" | "openai/form" | "openaiForm") {
        return (fields, questions);
    }
    let Some(props) = params
        .pointer("/requestedSchema/properties")
        .and_then(Value::as_object)
    else {
        return (fields, questions);
    };
    for (key, schema) in props {
        let ftype = schema
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("string")
            .to_string();
        let title = schema
            .get("title")
            .or_else(|| schema.get("description"))
            .and_then(Value::as_str)
            .unwrap_or(key.as_str());
        let mut options = Vec::new();
        let mut option_values = Vec::new();
        let mut multi_select = false;

        if ftype == "boolean" {
            options.push(json!({ "label": "Yes" }));
            option_values.push("true".to_string());
            options.push(json!({ "label": "No" }));
            option_values.push("false".to_string());
        } else if ftype == "array" {
            multi_select = true;
            if let Some(items) = schema.get("items").and_then(Value::as_object) {
                if let Some(enum_vals) = items.get("enum").and_then(Value::as_array) {
                    let names = items.get("enumNames").and_then(Value::as_array);
                    for (idx, v) in enum_vals.iter().enumerate() {
                        if let Some(wire) = v.as_str() {
                            let label = names
                                .and_then(|n| n.get(idx))
                                .and_then(Value::as_str)
                                .unwrap_or(wire);
                            options.push(json!({ "label": label }));
                            option_values.push(wire.to_string());
                        }
                    }
                } else if let Some(choices) = items
                    .get("anyOf")
                    .or_else(|| items.get("oneOf"))
                    .and_then(Value::as_array)
                {
                    for item in choices {
                        if let Some(wire) = item
                            .get("const")
                            .or_else(|| item.get("title"))
                            .and_then(Value::as_str)
                        {
                            let label = item.get("title").and_then(Value::as_str).unwrap_or(wire);
                            options.push(json!({ "label": label }));
                            option_values.push(wire.to_string());
                        }
                    }
                }
            }
        } else if let Some(enum_vals) = schema.get("enum").and_then(Value::as_array) {
            let names = schema.get("enumNames").and_then(Value::as_array);
            for (idx, v) in enum_vals.iter().enumerate() {
                if let Some(wire) = v.as_str() {
                    let label = names
                        .and_then(|n| n.get(idx))
                        .and_then(Value::as_str)
                        .unwrap_or(wire);
                    options.push(json!({ "label": label }));
                    option_values.push(wire.to_string());
                }
            }
        } else if let Some(one_of) = schema.get("oneOf").and_then(Value::as_array) {
            for item in one_of {
                if let Some(wire) = item
                    .get("const")
                    .or_else(|| item.get("title"))
                    .and_then(Value::as_str)
                {
                    let label = item.get("title").and_then(Value::as_str).unwrap_or(wire);
                    options.push(json!({ "label": label }));
                    option_values.push(wire.to_string());
                }
            }
        }
        fields.push(McpElicitationField {
            key: key.clone(),
            field_type: ftype,
            multi_select,
            option_values,
        });
        questions.push(json!({
            "id": key,
            "header": title,
            "question": format!("{message}: {title}"),
            "multiSelect": multi_select,
            "isOther": options.is_empty(),
            "options": options,
        }));
    }
    (fields, questions)
}

fn build_mcp_elicitation_response(
    fields: &[McpElicitationField],
    questions: &[Value],
    selections: &[Value],
) -> Value {
    let mut content = Map::new();
    for (idx, field) in fields.iter().enumerate() {
        let Some(sel) = selections.get(idx) else {
            continue;
        };
        let options = questions
            .get(idx)
            .and_then(|q| q.get("options"))
            .and_then(Value::as_array);
        let wire_for_index = |i: usize| -> Option<String> {
            field.option_values.get(i).cloned().or_else(|| {
                options
                    .and_then(|o| o.get(i))
                    .and_then(|o| o.get("label").and_then(Value::as_str))
                    .map(str::to_string)
            })
        };
        if field.field_type == "array" || field.multi_select {
            let mut vals = Vec::new();
            if let Some(indices) = sel.get("indices").and_then(Value::as_array) {
                for i in indices.iter().filter_map(Value::as_u64) {
                    if let Some(wire) = wire_for_index(i as usize) {
                        vals.push(Value::String(wire));
                    }
                }
            }
            if let Some(other) = sel
                .get("other")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                vals.push(Value::String(other.to_string()));
            }
            if !vals.is_empty() {
                content.insert(field.key.clone(), Value::Array(vals));
            }
            continue;
        }
        let raw_val = sel
            .get("other")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                sel.get("indices")
                    .and_then(Value::as_array)
                    .and_then(|arr| arr.first())
                    .and_then(Value::as_u64)
                    .and_then(|i| wire_for_index(i as usize))
            });
        let Some(val) = raw_val else {
            continue;
        };
        let json_val = match field.field_type.as_str() {
            "boolean" => Value::Bool(matches!(
                val.to_ascii_lowercase().as_str(),
                "yes" | "true" | "1"
            )),
            "integer" => val
                .parse::<i64>()
                .map(Value::from)
                .unwrap_or_else(|_| Value::String(val)),
            "number" => val
                .parse::<f64>()
                .ok()
                .and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .unwrap_or_else(|| Value::String(val)),
            _ => Value::String(val),
        };
        content.insert(field.key.clone(), json_val);
    }
    if content.is_empty() {
        json!({ "action": "decline" })
    } else {
        json!({ "action": "accept", "content": Value::Object(content) })
    }
}

fn build_codex_user_input_answers(questions: &[Value], selections: &[Value]) -> Value {
    let mut answers = Map::new();
    for (idx, q) in questions.iter().enumerate() {
        let q_id = q.get("id").and_then(Value::as_str).unwrap_or_default();
        if q_id.is_empty() {
            continue;
        }
        let Some(sel) = selections.get(idx) else {
            continue;
        };
        let mut vals = Vec::new();
        let options = q.get("options").and_then(Value::as_array);
        if let Some(indices) = sel.get("indices").and_then(Value::as_array) {
            for i in indices.iter().filter_map(Value::as_u64) {
                if let Some(label) = options
                    .and_then(|arr| arr.get(i as usize))
                    .and_then(|opt| opt.get("label").and_then(Value::as_str))
                {
                    vals.push(json!(label));
                }
            }
        }
        if let Some(other) = sel
            .get("other")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            vals.push(json!(other));
        }
        if !vals.is_empty() {
            answers.insert(q_id.to_string(), json!({ "answers": vals }));
        }
    }
    json!({ "answers": Value::Object(answers) })
}

fn cancel_all_pending_codex(transport: &CodexTransport, state: &Mutex<CodexState>) {
    let drained: Vec<PendingCodexRequest> = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.pending_requests.drain(..).collect()
    };
    for req in drained {
        match req.kind {
            CodexRequestKind::CommandApproval | CodexRequestKind::FileChangeApproval => {
                let _ = transport.respond(req.rpc_id, json!({ "decision": "cancel" }));
            }
            CodexRequestKind::PermissionsApproval { .. } => {
                let _ = transport.respond(req.rpc_id, json!({ "permissions": {} }));
            }
            CodexRequestKind::UserInput { .. } => {
                let _ = transport.respond(req.rpc_id, json!({ "answers": {} }));
            }
            CodexRequestKind::McpElicitation { .. } => {
                let _ = transport.respond(req.rpc_id, json!({ "action": "cancel" }));
            }
        }
    }
}

fn stop_codex_gracefully(
    transport: &CodexTransport,
    child: &mut Child,
    lifetime: &mut super::child_lifetime::ChildLifetime,
    child_pid: &AtomicU32,
) {
    transport.close_stdin();
    let deadline = SystemTime::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => {
                child_pid.store(0, Ordering::Release);
                lifetime.cleanup();
                return;
            }
            Ok(None) => {
                if SystemTime::now() >= deadline {
                    super::child_lifetime::force_kill_child(child);
                    child_pid.store(0, Ordering::Release);
                    lifetime.cleanup();
                    return;
                }
                thread::sleep(Duration::from_millis(50));
            }
            Err(_) => {
                child_pid.store(0, Ordering::Release);
                lifetime.cleanup();
                return;
            }
        }
    }
}

fn spawn_codex_stdout_reader(
    stdout: std::process::ChildStdout,
    t_out: Arc<CodexTransport>,
    st_out: Arc<Mutex<CodexState>>,
    act_out: CodexActivityReporter,
    gen_out: Arc<AtomicU64>,
    my_gen: u64,
) {
    thread::spawn(move || {
        let _exit_guard = CodexExitGuard {
            state: st_out.clone(),
            process_gen: gen_out.clone(),
            my_gen,
        };
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if gen_out.load(Ordering::Acquire) != my_gen {
                break;
            }
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    return;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    return;
                };
                t_out.spool_reply(&msg);
                super::screen_input::watch(&msg);
                if gen_out.load(Ordering::Acquire) != my_gen {
                    return;
                }
                {
                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                    s.last_event_at_ms = now_ms();
                }
                let has_method = msg.get("method").and_then(Value::as_str).is_some();
                let has_id = msg.get("id").is_some();

                // RPC response to our call.
                if !has_method && has_id {
                    if let Some(id) = msg.get("id").and_then(Value::as_u64) {
                        if let Some(tx) = t_out
                            .pending
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .remove(&id)
                        {
                            let _ = tx.send(msg);
                        }
                    }
                    return;
                }

                // Server-initiated request requiring a response (approvals / questions).
                if has_method && has_id {
                    let method = msg
                        .get("method")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let rpc_id = msg.get("id").cloned().unwrap_or(Value::Null);
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);
                    let allow_opts = vec![
                        AcpPermissionOption {
                            option_id: "accept".to_string(),
                            name: "Allow".to_string(),
                            kind: "allow_once".to_string(),
                        },
                        AcpPermissionOption {
                            option_id: "decline".to_string(),
                            name: "Deny".to_string(),
                            kind: "reject_once".to_string(),
                        },
                    ];

                    match method {
                        "item/commandExecution/requestApproval" => {
                            // A managed-network ask enforces the user's (or their admin's)
                            // network allowlist: it asks even at Full access, never auto-accepted.
                            let network_host = params
                                .pointer("/networkApprovalContext/host")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|h| !h.is_empty());
                            let network_ask = params
                                .get("networkApprovalContext")
                                .is_some_and(|v| !v.is_null())
                                || params
                                    .get("proposedNetworkPolicyAmendments")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty());
                            let command = match params.get("command").and_then(Value::as_str) {
                                Some(c) if !c.trim().is_empty() => c.to_string(),
                                _ if network_ask => match network_host {
                                    Some(host) => {
                                        let protocol = params
                                            .pointer("/networkApprovalContext/protocol")
                                            .and_then(Value::as_str)
                                            .unwrap_or("network");
                                        format!("Network access to {host} ({protocol})")
                                    }
                                    None => "Network access".to_string(),
                                },
                                _ if params.get("kind").and_then(Value::as_str)
                                    == Some("writeStdin") =>
                                {
                                    "Input to a running command".to_string()
                                }
                                _ => "shell command".to_string(),
                            };
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let (level, roots, cwd) = {
                                let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                (s.approval_level, s.writable_roots.clone(), s.cwd.clone())
                            };
                            let synthetic = json!({
                                "toolCall": {
                                    "name": "Bash",
                                    "kind": "execute",
                                    "rawInput": { "command": command },
                                }
                            });
                            let decision = if network_ask {
                                PermissionDecision::AskUser {
                                    reason: Some(super::CODEX_NETWORK_ASK_REASON.to_string()),
                                }
                            } else {
                                evaluate_permission(level, &synthetic, &allow_opts, &roots, &cwd)
                            };
                            let reason = match decision {
                                PermissionDecision::AutoApprove { .. } => {
                                    println!(
                                        "\r\n[Codex Native] Auto-approved ({}): Bash ({})",
                                        level.label(),
                                        command
                                    );
                                    let _ = std::io::stdout().flush();
                                    let _ = t_out.respond(rpc_id, json!({ "decision": "accept" }));
                                    return;
                                }
                                PermissionDecision::AskUser { reason } => reason,
                            };
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::CommandApproval,
                                tool_name: "Bash".to_string(),
                                summary: command,
                                tool_use_id,
                                reason,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "item/fileChange/requestApproval" => {
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            // Always consult the full cached `item/started` `changes` payload
                            // first (never letting `grantRoot` hide actual changed paths or
                            // `kind.move_path`), falling back to `params.changes` / `params.files`
                            // only when no cached item exists. If neither is present, fail
                            // closed (`locations: []`, `rawInput: {}`) so `evaluate_permission`
                            // asks the user.
                            let (cached_changes, level, roots, cwd) = {
                                let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let cached = tool_use_id
                                    .as_deref()
                                    .and_then(|id| s.file_change_items.get(id))
                                    .cloned();
                                (
                                    cached,
                                    s.approval_level,
                                    s.writable_roots.clone(),
                                    s.cwd.clone(),
                                )
                            };
                            let changes_val = cached_changes
                                .or_else(|| params.get("changes").cloned())
                                .or_else(|| params.get("files").cloned());
                            let locations = changes_val
                                .as_ref()
                                .map(extract_codex_change_locations)
                                .unwrap_or_default();
                            let raw_input = match changes_val {
                                Some(c) if !c.is_null() => json!({ "changes": c }),
                                _ => json!({}),
                            };
                            let summary = codex_file_change_summary(
                                &locations,
                                params.get("reason").and_then(Value::as_str),
                            );
                            let synthetic = json!({
                                "toolCall": {
                                    "name": "Edit",
                                    "kind": "edit",
                                    "rawInput": raw_input,
                                    "locations": locations,
                                }
                            });
                            let reason = match evaluate_permission(
                                level,
                                &synthetic,
                                &allow_opts,
                                &roots,
                                &cwd,
                            ) {
                                PermissionDecision::AutoApprove { .. } => {
                                    println!(
                                        "\r\n[Codex Native] Auto-approved ({}): Edit ({})",
                                        level.label(),
                                        summary.replace('\n', ", ")
                                    );
                                    let _ = std::io::stdout().flush();
                                    let _ = t_out.respond(rpc_id, json!({ "decision": "accept" }));
                                    return;
                                }
                                PermissionDecision::AskUser { reason } => reason,
                            };
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::FileChangeApproval,
                                tool_name: "Edit".to_string(),
                                summary,
                                tool_use_id,
                                reason,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "item/permissions/requestApproval" => {
                            let level = st_out
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .approval_level;
                            let permissions =
                                params.get("permissions").cloned().unwrap_or(json!({}));
                            if level == AcpApprovalLevel::FullAccess {
                                // Always scope `"turn"` (never `"session"`).
                                let _ = t_out.respond(
                                    rpc_id,
                                    json!({ "permissions": permissions, "scope": "turn" }),
                                );
                                return;
                            }
                            let summary = params
                                .get("reason")
                                .and_then(Value::as_str)
                                .unwrap_or("Additional permissions requested")
                                .to_string();
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::PermissionsApproval { permissions },
                                tool_name: "Permissions".to_string(),
                                summary,
                                tool_use_id,
                                reason: None,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "item/tool/requestUserInput" => {
                            let questions = params
                                .get("questions")
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            let tool_use_id = params
                                .get("itemId")
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let summary = questions
                                .first()
                                .and_then(|q| q.get("question"))
                                .and_then(Value::as_str)
                                .unwrap_or("Question")
                                .to_string();
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::UserInput { questions },
                                tool_name: "requestUserInput".to_string(),
                                summary,
                                tool_use_id,
                                reason: None,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        "mcpServer/elicitation/request" => {
                            let skip = {
                                let state = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                skip_codex_mcp_approval(&state, &params)
                            };
                            if skip {
                                // One call only. Persisting would also silence later Ask chats.
                                let _ = t_out.respond(rpc_id, json!({ "action": "accept" }));
                                return;
                            }
                            let (fields, questions) = build_mcp_elicitation_questions(&params);
                            let server_name = params
                                .get("serverName")
                                .and_then(Value::as_str)
                                .unwrap_or("MCP server");
                            let message = params
                                .get("message")
                                .and_then(Value::as_str)
                                .unwrap_or("Input requested");
                            let url = params
                                .get("url")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty());
                            let summary = match url {
                                Some(u) => format!("{server_name}: {message} ({u})"),
                                None => format!("{server_name}: {message}"),
                            };
                            let tool_use_id = params
                                .get("elicitationId")
                                .or_else(|| params.get("itemId"))
                                .and_then(Value::as_str)
                                .map(str::to_string);
                            let pending = PendingCodexRequest {
                                rpc_id,
                                kind: CodexRequestKind::McpElicitation { fields, questions },
                                tool_name: format!("MCP ({server_name})"),
                                summary,
                                tool_use_id,
                                reason: None,
                                thread_id: params
                                    .get("threadId")
                                    .and_then(Value::as_str)
                                    .map(str::to_string),
                            };
                            let was_empty = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let empty = s.pending_requests.is_empty();
                                s.pending_requests.push_back(pending);
                                empty
                            };
                            if was_empty {
                                act_out.sync();
                            }
                        }
                        other => {
                            t_out.respond_error(
                                rpc_id,
                                -32601,
                                &format!("Unsupported Codex client method: {other}"),
                            );
                        }
                    }
                    return;
                }

                // Notifications from Codex app-server.
                let method = msg
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let params = msg.get("params").unwrap_or(&Value::Null);
                // Codex settled one of its requests itself (the turn moved on, the item was
                // cancelled, another client answered): drop its card, for any thread, so a stale
                // Allow cannot answer a request Codex no longer waits for.
                if method == "serverRequest/resolved" {
                    if let Some(request_id) = params.get("requestId") {
                        let removed = {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            let before = s.pending_requests.len();
                            s.pending_requests.retain(|p| &p.rpc_id != request_id);
                            s.pending_requests.len() != before
                        };
                        if removed {
                            act_out.sync();
                        }
                    }
                    return;
                }
                /*
                CDXC:AgentProviders 2026-11-28 WHY:
                GitHub #791: one `codex app-server` runs the lead thread and every sub-agent thread
                it spawns, and sends each thread's turn, item, delta, token-usage and name
                notifications on the same stream, told apart only by `threadId`. Read as the lead's,
                three sub-agents' replies streamed into the parent's live message, spliced mid-word
                on a long job; a child's `turn/started` also took over the lead's active turn id.
                The lead keeps only its own thread's notifications. A sub-agent's text reaches the
                chat through its own rollout (the Subagents card and viewer). Requests that need an
                answer (a child's approval) were handled above and still surface.
                */
                if let Some(event_thread) = params.get("threadId").and_then(Value::as_str) {
                    let own_thread = st_out
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .thread_id
                        .clone();
                    if own_thread.is_some_and(|own| own != event_thread) {
                        return;
                    }
                }
                if method == "mcpServer/startupStatus/updated" {
                    if let Err(error) = crate::connectors::codex_mcp::record(params) {
                        eprintln!("Could not update Codex MCP status: {error}");
                    }
                    return;
                }
                if notices::CodexNotices::handles(method) {
                    let changed = st_out
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .notices
                        .on_notification(method, params, &now_iso_rfc3339());
                    if changed {
                        act_out.sync();
                    }
                    return;
                }
                match method {
                    "turn/started" => {
                        let tid = params
                            .pointer("/turn/id")
                            .or_else(|| params.get("turnId"))
                            .and_then(Value::as_str);
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(tid_str) = tid {
                            if s.ignored_turn_ids.iter().any(|id| id == tid_str) {
                                return;
                            }
                            if s.completed_turn_ids.iter().any(|id| id == tid_str) {
                                return;
                            }
                            if s.recovery.as_ref().is_some_and(|r| r.waiting()) {
                                s.recovery = None;
                            }
                            s.active_turn_id = Some(tid_str.to_string());
                        }
                        s.awaiting_turn_start = false;
                        s.working = true;
                        drop(s);
                        act_out.sync();
                    }
                    "turn/completed" => {
                        let completed_tid = params
                            .pointer("/turn/id")
                            .or_else(|| params.get("turnId"))
                            .and_then(Value::as_str);
                        let turn_status = params
                            .pointer("/turn/status")
                            .or_else(|| params.get("status"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_ascii_lowercase();
                        let turn_interrupted = matches!(
                            turn_status.as_str(),
                            "interrupted" | "cancelled" | "canceled" | "aborted"
                        );
                        let turn_error = params
                            .pointer("/turn/error")
                            .or_else(|| params.get("error"))
                            .filter(|v| !v.is_null())
                            .and_then(|err| {
                                let msg = codex_error_text(err)?;
                                let code = codex_error_info_code(err.get("codexErrorInfo"));
                                Some((code, msg))
                            });
                        let turn_failed = turn_status == "failed" || turn_error.is_some();
                        let (retrying, orphaned) = {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(id) = completed_tid {
                                if s.completed_turn_ids.iter().any(|done| done == id) {
                                    return;
                                }
                                push_capped_turn_id(&mut s.completed_turn_ids, id.to_string());
                                if remove_turn_id(&mut s.ignored_turn_ids, id)
                                    || s.active_turn_id
                                        .as_deref()
                                        .is_some_and(|active| active != id)
                                {
                                    return;
                                }
                            }
                            if (s.awaiting_turn_start && s.active_turn_id.is_none())
                                || s.recovery.as_ref().is_some_and(|r| r.waiting())
                            {
                                return;
                            }
                            let interrupted = turn_interrupted || s.last_turn_interrupted;
                            // Some releases only send the native error code on the preceding error event.
                            let previous = s.last_error.take();
                            let failure = match (turn_error, previous) {
                                (Some((None, message)), Some((code, _))) if turn_failed => {
                                    Some((code, message))
                                }
                                (Some(error), _) => Some(error),
                                (None, previous) => previous,
                            };
                            let retrying = !interrupted
                                && turn_status == "failed"
                                && s.working
                                && !s.compacting
                                && !s.pending_profile_reload
                                && completed_tid.is_some()
                                && completed_tid == s.active_turn_id.as_deref()
                                && failure.as_ref().is_some_and(|(code, msg)| {
                                    s.recovery.as_mut().is_some_and(|r| {
                                        r.schedule(code.as_deref().unwrap_or_default(), msg)
                                    })
                                });
                            s.working = retrying;
                            if !retrying {
                                s.recovery = None;
                            }
                            s.compacting = false;
                            s.compacting_started_at = None;
                            if interrupted || retrying {
                                s.last_turn_interrupted = interrupted;
                                s.last_error = None;
                                s.last_turn_stop_error = None;
                            } else if let Some((code, msg)) = failure {
                                s.last_turn_stop_error =
                                    Some(code.clone().unwrap_or_else(|| "error".to_string()));
                                s.last_error = Some((code, msg));
                            } else if turn_failed && s.last_turn_stop_error.is_none() {
                                s.last_turn_stop_error = Some("error".to_string());
                            }
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.file_change_items.clear();
                            s.clear_live_turn_output();
                            (retrying, take_own_thread_requests(&mut s))
                        };
                        for req in orphaned {
                            match req.kind {
                                CodexRequestKind::CommandApproval
                                | CodexRequestKind::FileChangeApproval => {
                                    let _ =
                                        t_out.respond(req.rpc_id, json!({ "decision": "cancel" }));
                                }
                                CodexRequestKind::PermissionsApproval { .. } => {
                                    let _ = t_out.respond(req.rpc_id, json!({ "permissions": {} }));
                                }
                                CodexRequestKind::UserInput { .. } => {
                                    let _ = t_out.respond(req.rpc_id, json!({ "answers": {} }));
                                }
                                CodexRequestKind::McpElicitation { .. } => {
                                    let _ =
                                        t_out.respond(req.rpc_id, json!({ "action": "cancel" }));
                                }
                            }
                        }
                        if retrying {
                            println!("[Codex Native] Retrying on the same thread...");
                        } else {
                            println!("[Codex Native] Turn finished.");
                        }
                        let _ = std::io::stdout().flush();
                        act_out.sync();
                    }
                    "item/agentMessage/delta" => {
                        if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            s.retry_started_at = None;
                            s.retry_message = None;
                            if s.live_stream_started_at.is_none() {
                                s.live_stream_started_at = Some(now_iso_rfc3339());
                            }
                            append_bounded(&mut s.live_stream_text, delta, LIVE_STREAM_MAX_CHARS);
                            s.live_tool_label = None;
                            s.live_tool_detail = None;
                            s.live_tool_started_at = None;
                        }
                    }
                    "item/reasoning/summaryTextDelta" | "item/reasoning/textDelta" => {
                        if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if s.live_thought_started_at.is_none() {
                                s.live_thought_started_at = Some(now_iso_rfc3339());
                            }
                            append_bounded(&mut s.live_thought_text, delta, LIVE_STREAM_MAX_CHARS);
                        }
                    }
                    "item/started" => {
                        {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            s.retry_started_at = None;
                            s.retry_message = None;
                        }
                        if let Some(item) = params.get("item") {
                            let itype =
                                item.get("type").and_then(Value::as_str).unwrap_or_default();
                            // Each agent message and reasoning item is a row of its own in the
                            // rollout; the live message and thought start over with it.
                            if itype == "agentMessage" {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.live_stream_text.clear();
                                s.live_stream_started_at = None;
                            } else if itype == "reasoning" {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.live_thought_text.clear();
                                s.live_thought_started_at = None;
                            }
                            if matches!(itype, "commandExecution" | "fileChange" | "mcpToolCall") {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                end_live_segment!(s);
                                if itype == "fileChange" {
                                    if let Some(item_id) = item.get("id").and_then(Value::as_str) {
                                        if let Some(changes) = item.get("changes") {
                                            s.file_change_items
                                                .insert(item_id.to_string(), changes.clone());
                                        }
                                    }
                                }
                                let tool = item.get("tool").and_then(Value::as_str);
                                s.live_tool_label = Some(tool.unwrap_or(itype).to_string());
                                s.live_tool_detail = item
                                    .get("command")
                                    .and_then(Value::as_str)
                                    .or(tool)
                                    .map(str::to_string);
                                s.live_tool_started_at = Some(now_iso_rfc3339());
                            }
                        }
                    }
                    "item/completed" => {
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        if params.pointer("/item/type").and_then(Value::as_str)
                            == Some("userMessage")
                            && s.active_turn_id.is_some()
                            && params.get("turnId").and_then(Value::as_str)
                                == s.active_turn_id.as_deref()
                        {
                            if let Some(r) = s.recovery.as_mut() {
                                r.record_input();
                            }
                        }
                        if let Some(item_id) = params
                            .pointer("/item/id")
                            .or_else(|| params.get("itemId"))
                            .and_then(Value::as_str)
                        {
                            s.file_change_items.remove(item_id);
                        }
                        s.live_tool_label = None;
                        s.live_tool_detail = None;
                        s.live_tool_started_at = None;
                    }
                    "account/rateLimits/updated" => {
                        super::live_rate_limits::codex_notification(params);
                    }
                    "thread/tokenUsage/updated" => {
                        if let Some(tu) = params.get("tokenUsage") {
                            let used = tu
                                .pointer("/last/totalTokens")
                                .or_else(|| tu.pointer("/total/totalTokens"))
                                .and_then(Value::as_u64);
                            let window = tu.get("modelContextWindow").and_then(Value::as_u64);
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(u) = used.filter(|v| *v > 0) {
                                s.usage_used_tokens = Some(u);
                            }
                            if let Some(w) = window.filter(|v| *v > 0) {
                                s.usage_window_size = Some(w);
                            }
                        }
                    }
                    "error" => {
                        if let Some(id) = params.get("turnId").and_then(Value::as_str) {
                            let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if s.completed_turn_ids.iter().any(|done| done == id)
                                || s.active_turn_id
                                    .as_deref()
                                    .is_some_and(|active| active != id)
                            {
                                return;
                            }
                        }
                        let will_retry = params
                            .get("willRetry")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if will_retry {
                            // Codex retries a dropped stream or an overloaded API by itself, with
                            // no limit. Each notice refreshes `lastEventAtMs`, so no stall check
                            // ever fires; the poll loop ends the turn after `CODEX_RETRY_BUDGET`.
                            let err_obj = params.get("error").unwrap_or(params);
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            if s.working {
                                s.retry_started_at.get_or_insert_with(Instant::now);
                                s.retry_message = codex_error_text(err_obj);
                            }
                        } else {
                            let err_obj = params.get("error").unwrap_or(params);
                            let msg = codex_error_text(err_obj);
                            let code = codex_error_info_code(err_obj.get("codexErrorInfo"));
                            if let Some(msg) = msg {
                                eprintln!("[Codex Native] API error: {msg}");
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.last_turn_stop_error =
                                    Some(code.clone().unwrap_or_else(|| "error".to_string()));
                                s.last_error = Some((code, msg));
                            }
                        }
                    }
                    "thread/compacted" => {
                        let should_sync = {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            s.compacting = false;
                            s.compacting_started_at = None;
                            if s.working && s.active_turn_id.is_none() && s.recovery.is_none() {
                                s.working = false;
                                true
                            } else {
                                false
                            }
                        };
                        if should_sync {
                            act_out.sync();
                        }
                    }
                    "thread/name/updated" => {
                        if let Some(name) = params
                            .get("threadName")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|v| !v.is_empty())
                        {
                            st_out
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .session_title = Some(name.to_string());
                        }
                    }
                    _ => {}
                }
            }));
            if res.is_err() {
                eprintln!("[Codex Native] Warning: recovered from panic in stdout reader.");
            }
        }
        // stdout closed (Codex exited) or this process generation was replaced: no reply can
        // come any more. Dropping the waiters' senders makes every pending `call` return at
        // once instead of waiting out its full timeout.
        t_out
            .pending
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    });
}

/// CDXC:AgentProviders 2026-12-13 WHY: Codex 0.177.3 holds an exclusive writer from thread/resume until its app-server exits, even when idle. Restoring the host to show history must neither block ChatGPT's Archive nor unarchive a thread. Send, steer and rewind open it on demand. Fresh sessions and explicit forks still need their new identity immediately.
pub(super) fn run(spec: &AcpAgentSpec, parsed: HostArgs) -> i32 {
    let cwd_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cwd_path.to_string_lossy().to_string();
    let writable_roots = canonicalize_writable_roots(&cwd_path, &parsed.writable_roots);
    let endpoint = GxserverEndpoint::from_env_or_secret_file(parsed.channel_secret_file.as_deref());
    if let Some(ep) = endpoint.as_ref() {
        super::live_rate_limits::install(ep);
    }
    let spool_session_id = endpoint
        .as_ref()
        .map(|ep| ep.session_id.clone())
        .unwrap_or_else(|| format!("local-{}", std::process::id()));

    println!("Ghostex Native Host · {} · Starting...", spec.display_name);
    let _ = std::io::stdout().flush();

    let gx_paths = crate::paths::get_gxserver_paths(None);
    let signal_guard = TerminationSignalGuard::install();

    let Some((mut acp_envs, prog, mut argv)) =
        build_acp_server_argv(spec, parsed.cli_command.as_deref(), &parsed.profile)
    else {
        let msg = "Invalid Codex Native command.";
        eprintln!("{msg}");
        super::host::report_driver_startup_error(endpoint.as_ref(), spec.family, msg, false);
        return 1;
    };
    // Synthesize Ghostex's own server-side Codex flags strictly from `parsed.profile` and Ghostex
    // settings (never from untrusted command strings).
    for (k, v) in &parsed.profile.connector_envs {
        if is_allowed_connector_env_key(k) {
            argv.push("-c".to_string());
            argv.push(format!(
                "shell_environment_policy.set.{k}={}",
                serde_json::to_string(v).unwrap_or_default()
            ));
        }
    }
    if parsed.profile.gbot_computer_use_off {
        let codex_home = acp_envs
            .iter()
            .find(|(k, _)| k == "CODEX_HOME")
            .map(|(_, v)| PathBuf::from(v));
        for srv in crate::agents::codex_disabled_screen_servers(codex_home.as_deref()) {
            argv.push("-c".to_string());
            argv.push(format!("mcp_servers.{srv}.enabled=false"));
        }
    }
    if parsed.profile.lean_worker {
        for feat in crate::agents::lean_codex_disabled_features_if_enabled() {
            argv.push("--disable".to_string());
            argv.push(feat);
        }
    }
    // A coordinator's Codex starts without native subagents (multi_agent / multi_agent_v2) so it
    // starts Ghostex worker threads instead; worker threads keep their subagents
    // (CDXC:Coordinators 2026-12-09 in coordinators/question_ping.rs). Coordinator v2 also drops
    // unused lean Codex features to slim its context floor (Q1094).
    if crate::coordinators::launched_as_coordinator() {
        let disabled = if crate::coordinators::launched_as_v2_coordinator() {
            crate::agents::coordinator_v2_codex_disabled_features()
        } else {
            crate::agents::coordinator_codex_disabled_features()
        };
        for feat in disabled {
            if !argv
                .windows(2)
                .any(|pair| pair[0] == "--disable" && pair[1] == feat)
            {
                argv.push("--disable".to_string());
                argv.push(feat);
            }
        }
        if crate::coordinators::launched_as_v2_coordinator()
            && !argv.iter().any(|arg| arg.contains("project_doc_max_bytes"))
        {
            argv.push("-c".to_string());
            argv.push(crate::coordinators::CODEX_SKIP_PROJECT_DOC_CONFIG.to_string());
        }
    }
    if super::driver_claude::background_compaction_enabled() {
        let codex_home = acp_envs
            .iter()
            .find(|(k, _)| k == "CODEX_HOME")
            .map(|(_, v)| PathBuf::from(v))
            .or_else(|| {
                std::env::var_os("CODEX_HOME")
                    .filter(|home| !home.is_empty())
                    .map(PathBuf::from)
            });
        argv.extend(
            crate::agents::codex_lean::codex_background_compaction_flags(
                codex_home.as_deref(),
                super::driver_claude::background_compaction_saved_on(),
            ),
        );
    }
    argv.extend(crate::connectors::native_connector_tool_args("codex"));
    // A GBot chat opened through its API gets none: strangers write its messages.
    if !parsed.profile.gbot_api_chat {
        argv.extend(crate::ghostex_tools::native_tool_args("codex"));
    }
    // Last, so what is read from the normal Codex folder above is, and the flags win.
    let chat = parsed.resume_session_id.as_deref();
    if argv.first().is_some_and(|word| word == "run") {
        for (key, value) in crate::codex_workers::through_account(chat, account_codex_bin()) {
            acp_envs.retain(|(name, _)| *name != key);
            acp_envs.push((key, value));
        }
    } else {
        crate::codex_workers::apply(&mut acp_envs, &prog, &mut argv, chat);
    }

    let use_cli_default = parsed.approval_level.is_none() && !parsed.read_only;
    let initial_approval_level = if parsed.read_only {
        AcpApprovalLevel::Ask
    } else {
        parsed.approval_level.unwrap_or(AcpApprovalLevel::Ask)
    };
    // Whether the chat runs on Ghostex's deny profiles. The profiles themselves are written at
    // each start of Codex (`CodexSpawnConfig::deny_profiles`).
    let deny_chat = crate::agents::codex_deny_paths_for_session(
        Some(&cwd),
        parsed.profile.gbot_chat,
        parsed.profile.gbot_api_chat,
    )
    .map(|(is_api, _)| {
        (
            if is_api {
                CodexDenyMode::GbotApi
            } else {
                CodexDenyMode::HomeOrGbot
            },
            CodexDenyChat {
                gbot_chat: parsed.profile.gbot_chat,
                gbot_api_chat: parsed.profile.gbot_api_chat,
            },
        )
    });
    let (deny_mode, init_profile, deny_chat) = match deny_chat {
        Some((mode, chat)) => {
            // CDXC:AgentSandbox 2026-11-30 WHY:
            // 12.5.0 smoke on Linux (2026-11-28): `codex app-server` (codex-cli 0.172.0, macOS too)
            // exits at once with "config defines `[permissions]` profiles but does not set
            // `default_permissions`" when profiles come on its command line without a default, so
            // the starting profile was the launch default as well. Since the profiles moved into
            // the thread open (`keep_default::thread_profile_config`) the command line carries no
            // profile, only a built-in default (`keep_default::LAUNCH_DEFAULT_FLAG`);
            // `thread/start`, `thread/resume` and `thread/fork` define and pick the profile.
            let prof = desired_codex_profile(mode, initial_approval_level, parsed.read_only);
            (mode, prof, Some(chat))
        }
        None => (CodexDenyMode::None, None, None),
    };

    let record_target = endpoint
        .as_ref()
        .map(super::child_lifetime::ChildRecordTarget::from_endpoint);
    let spawn_cfg = CodexSpawnConfig {
        prog,
        argv,
        acp_envs,
        cwd: cwd.clone(),
        spool_session_id,
        record_target: record_target.clone(),
        deny: deny_chat,
    };

    let file_instructions = parsed
        .profile
        .append_system_prompt_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| text.trim().to_string())
        .filter(|s| !s.is_empty());
    let combined_developer_instructions = match (
        parsed
            .profile
            .developer_instructions
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty()),
        file_instructions.as_deref(),
    ) {
        (Some(inline), Some(file_text)) => Some(format!("{inline}\n\n{file_text}")),
        (Some(inline), None) => Some(inline.to_string()),
        (None, Some(file_text)) => Some(file_text.to_string()),
        (None, None) => None,
    };

    let state = Arc::new(Mutex::new(CodexState::new(
        initial_approval_level,
        use_cli_default,
        parsed.read_only,
        deny_mode,
        init_profile,
        combined_developer_instructions,
        cwd_path.clone(),
        writable_roots,
        parsed.model.clone(),
        parsed.effort.clone(),
    )));
    let activity = CodexActivityReporter::start(endpoint.clone(), state.clone());
    let shutting_down = Arc::new(AtomicBool::new(false));
    let child_pid = Arc::new(AtomicU32::new(0));
    let active_transport: Arc<Mutex<Option<Arc<CodexTransport>>>> = Arc::new(Mutex::new(None));
    // A restored host can answer state and preference requests from the saved identity.
    // Keep generation one (including its sign-in check) for the first actual child.
    let deferred = parsed
        .resume_session_id
        .as_deref()
        .map(str::trim)
        .filter(|id| !id.is_empty() && !parsed.fork_session && !parsed.open_now);
    let process_gen = Arc::new(AtomicU64::new(u64::from(deferred.is_none())));

    let mut proc_opt = if let Some(id) = deferred {
        state.lock().unwrap_or_else(|p| p.into_inner()).thread_id = Some(id.to_owned());
        None
    } else {
        match spawn_and_init_codex(
            &spawn_cfg,
            parsed.resume_session_id.as_deref(),
            parsed.fork_session,
            OpenReason::Continue,
            initial_approval_level,
            use_cli_default,
            parsed.read_only,
            init_profile,
            &state,
            &activity,
            &child_pid,
            &active_transport,
            &process_gen,
            1,
        ) {
            Ok(proc) => Some(proc),
            Err(err) => {
                eprintln!("{err}");
                super::host::report_driver_startup_error(
                    endpoint.as_ref(),
                    spec.family,
                    &err,
                    super::startup_error::looks_like_auth_error(&err),
                );
                return 1;
            }
        }
    };

    #[cfg(unix)]
    {
        let pid_sig = child_pid.clone();
        let transport_sig = active_transport.clone();
        let down_sig = shutting_down.clone();
        let ep_sig = endpoint.clone();
        let target_sig = record_target.clone();
        thread::spawn(move || {
            if super::host::wait_for_termination(&down_sig) {
                down_sig.store(true, Ordering::Release);
                if let Some(t) = transport_sig
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .take()
                {
                    t.close_stdin();
                }
                let pid = pid_sig.swap(0, Ordering::AcqRel);
                super::child_lifetime::terminate_child_on_host_signal(pid, target_sig.as_ref());
                if let Some(ep) = ep_sig.as_ref() {
                    ep.close_channel();
                }
                std::process::exit(143);
            }
        });
    }

    let thread_id = state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .thread_id
        .clone();
    println!(
        "Ghostex Native Host · {} · Ready (thread: {})",
        spec.display_name,
        thread_id.as_deref().unwrap_or("pending")
    );
    let _ = std::io::stdout().flush();
    activity.sync();

    // 4. Main `/api/agentChatChannel` long-poll loop.
    let mut switch_to_cli_requested = false;
    let capabilities = json!([
        "acp",
        "send",
        "mid_turn_send",
        "steer",
        "abort",
        "approve",
        "answer_question",
        "model",
        "mode",
        "state",
        "switch_to_cli",
        "rewind",
        "turn_options",
        "dismiss_notice",
        "open"
    ]);
    let channel_agent = format!("acp:{}", spec.family);
    let mut reconnecting = false;
    let mut crash_restarts: VecDeque<Instant> = VecDeque::new();

    'host: loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        if state.lock().unwrap_or_else(|p| p.into_inner()).child_exited {
            let now = Instant::now();
            while crash_restarts
                .front()
                .is_some_and(|at| now.duration_since(*at) > Duration::from_secs(60))
            {
                crash_restarts.pop_front();
            }
            if crash_restarts.len() >= 3 {
                println!("\r\n[Codex Native] Agent process exited repeatedly; stopping host.");
                break;
            }
            crash_restarts.push_back(now);
            println!("\r\n[Codex Native] Agent process exited unexpectedly; restarting...");
            let _ = std::io::stdout().flush();
            thread::sleep(Duration::from_millis(500));
            match restart_codex_process(
                &mut proc_opt,
                &spawn_cfg,
                &state,
                &activity,
                &child_pid,
                &active_transport,
                &process_gen,
                OpenReason::Maintenance,
            ) {
                Ok(()) => {
                    println!(
                        "\r\n[Codex Native] Agent process restarted and conversation resumed."
                    );
                    let _ = std::io::stdout().flush();
                    activity.sync();
                    continue;
                }
                Err(err) => {
                    eprintln!("[Codex Native] Failed to restart crashed agent process: {err}");
                    break;
                }
            }
        }
        if let Some(proc) = proc_opt.as_ref() {
            recovery::poll(proc, &state, &activity);
        }
        let stalled_retry_message = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            match s.retry_started_at {
                Some(at) if s.working && at.elapsed() >= CODEX_RETRY_BUDGET => {
                    let said = s
                        .retry_message
                        .take()
                        .unwrap_or_else(|| "Codex could not reach the model.".to_string());
                    s.retry_started_at = None;
                    let msg = format!("Codex kept retrying for 10 minutes and gave up: {said}");
                    s.last_turn_stop_error = Some("error".to_string());
                    s.last_error = Some((None, msg.clone()));
                    Some(msg)
                }
                Some(_) if !s.working => {
                    s.retry_started_at = None;
                    s.retry_message = None;
                    None
                }
                _ => None,
            }
        };
        if let Some(stalled_message) = stalled_retry_message {
            eprintln!("[Codex Native] Retries ran past the budget; ending the turn.");
            interrupt_active_codex_turn(&proc_opt, &state);
            if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                if let Err(err) = restart_codex_process(
                    &mut proc_opt,
                    &spawn_cfg,
                    &state,
                    &activity,
                    &child_pid,
                    &active_transport,
                    &process_gen,
                    OpenReason::Maintenance,
                ) {
                    eprintln!("[Codex Native] Failed to restart after stalled retries: {err}");
                }
            }
            // A failed turn, not one the user stopped: re-apply the stalled-retry error after
            // interrupt/restart cleared interrupted-turn errors.
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.last_turn_interrupted = false;
                s.last_turn_stop_error = Some("error".to_string());
                s.last_error = Some((None, stalled_message));
            }
            activity.sync();
        }
        let Some(ep) = endpoint.as_ref() else {
            thread::sleep(Duration::from_millis(500));
            continue;
        };
        let is_working_now = state.lock().unwrap_or_else(|p| p.into_inner()).working;
        let mut poll_params = json!({
            "action": "poll",
            "sessionRef": ep.session_ref,
            "agent": channel_agent,
            "pid": std::process::id(),
            "instance": ep.instance,
            "version": 1,
            "capabilities": capabilities,
        });
        if is_working_now {
            poll_params["holdMs"] = json!(1500);
        }
        if let Some(secret) = ep.channel_secret.as_deref() {
            poll_params["channelSecret"] = json!(secret);
        }
        let poll_body = json!({
            "requestId": format!("acp-poll-{}", now_ms()),
            "params": poll_params,
        });
        let resp = match ep.post_json("/api/agentChatChannel", poll_body, Duration::from_secs(28)) {
            Ok(resp) => {
                let newly_registered = resp
                    .pointer("/result/newlyRegistered")
                    .or_else(|| resp.get("newlyRegistered"))
                    .and_then(Value::as_bool)
                    == Some(true);
                let mut had_desired_approval = false;
                if let Some(desired) = resp
                    .pointer("/result/desiredApprovalLevel")
                    .or_else(|| resp.get("desiredApprovalLevel"))
                    .and_then(Value::as_str)
                    .and_then(AcpApprovalLevel::parse)
                {
                    had_desired_approval = true;
                    let (current, is_cli_default) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.approval_level, s.use_cli_default)
                    };
                    if desired != current || is_cli_default {
                        if let Err(err) = apply_codex_approval_level(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            desired,
                        ) {
                            eprintln!(
                                "[Codex Native] Warning: could not sync approval level: {err}"
                            );
                        }
                    }
                }
                if reconnecting || newly_registered || had_desired_approval {
                    reconnecting = false;
                    activity.sync();
                }
                resp
            }
            Err(_) => {
                reconnecting = true;
                thread::sleep(POLL_RETRY_DELAY);
                continue;
            }
        };
        let commands = resp
            .pointer("/result/commands")
            .or_else(|| resp.get("commands"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut cmd_iter = commands.into_iter();
        while let Some(cmd) = cmd_iter.next() {
            let id = cmd.get("id").and_then(Value::as_str).unwrap_or_default();
            let kind = cmd.get("kind").and_then(Value::as_str).unwrap_or_default();
            let params = cmd.get("params").cloned().unwrap_or(Value::Null);
            // The first deferred launch is still startup. A signed-out host must
            // hand the queued prompt to the normal sign-in flow, then stop polling
            // (another poll would clear the startup error).
            let first_open = process_gen.load(Ordering::Acquire) == 0;
            let mut open_failed = |err: &str| {
                if first_open {
                    let auth = super::startup_error::looks_like_auth_error(err);
                    ep.close_channel();
                    ep.report_startup_error(spec.family, err, auth);
                    ep.defer_batched_commands_on_restart(cmd_iter.by_ref());
                    if auth && matches!(kind, "send" | "steer") {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_RESTARTING"));
                        return;
                    }
                }
                ep.ack(id, false, Value::Null, Some(err));
            };
            match kind {
                "state" => {
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "abort" => {
                    interrupt_active_codex_turn(&proc_opt, &state);
                    let needs_restart = state.lock().unwrap_or_else(|p| p.into_inner()).working;
                    if needs_restart {
                        process_gen.fetch_add(1, Ordering::AcqRel);
                        *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
                        if let Some(mut old) = proc_opt.take() {
                            cancel_all_pending_codex(&old.transport, &state);
                            stop_codex_gracefully(
                                &old.transport,
                                &mut old.child,
                                &mut old.lifetime,
                                &child_pid,
                            );
                        }
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.working = false;
                            s.compacting = false;
                            s.compacting_started_at = None;
                            s.last_turn_interrupted = true;
                            s.last_error = None;
                            s.last_turn_stop_error = None;
                            s.child_pid = 0;
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.file_change_items.clear();
                            s.pending_requests.clear();
                            s.clear_live_turn_output();
                        }
                    }
                    activity.sync();
                    ep.ack(id, true, json!({ "aborted": true }), None);
                    if needs_restart {
                        ep.defer_batched_commands_on_restart(cmd_iter.by_ref());
                        if let Err(err) = restart_codex_process(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            OpenReason::Maintenance,
                        ) {
                            eprintln!(
                                "[Codex Native] Warning: could not restart Codex after stop: {err}"
                            );
                        }
                        break;
                    }
                }
                "approve" => {
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
                    let decision = params
                        .get("decision")
                        .and_then(Value::as_str)
                        .unwrap_or("allow");
                    let target_tool_use_id = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let req = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(wanted) = target_tool_use_id {
                            s.pending_requests
                                .iter()
                                .position(|p| {
                                    !p.is_question() && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| !p.is_question())
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("No pending Codex approval."));
                        continue;
                    };
                    let norm = decision.trim().to_ascii_lowercase();
                    let is_deny = matches!(
                        norm.as_str(),
                        "deny"
                            | "reject"
                            | "reject_once"
                            | "reject_always"
                            | "decline"
                            | "escape"
                            | "cancel"
                            | "\x1b"
                            | "n"
                            | "no"
                    );
                    let res = match req.kind {
                        CodexRequestKind::CommandApproval
                        | CodexRequestKind::FileChangeApproval => {
                            let val = if is_deny { "decline" } else { "accept" };
                            proc.transport
                                .respond(req.rpc_id, json!({ "decision": val }))
                        }
                        CodexRequestKind::PermissionsApproval { permissions } => {
                            if is_deny {
                                proc.transport
                                    .respond(req.rpc_id, json!({ "permissions": {} }))
                            } else {
                                proc.transport.respond(
                                    req.rpc_id,
                                    json!({ "permissions": permissions, "scope": "turn" }),
                                )
                            }
                        }
                        CodexRequestKind::McpElicitation { .. } => {
                            let action = if is_deny { "decline" } else { "accept" };
                            proc.transport
                                .respond(req.rpc_id, json!({ "action": action }))
                        }
                        CodexRequestKind::UserInput { .. } => {
                            proc.transport.respond(req.rpc_id, json!({ "answers": {} }))
                        }
                    };
                    match res {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "answer_question" => {
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
                    let selections = params
                        .get("selections")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let target_tool_use_id = params
                        .get("toolUseId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty());
                    let req = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(wanted) = target_tool_use_id {
                            s.pending_requests
                                .iter()
                                .position(|p| {
                                    p.is_question() && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| p.is_question())
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION"));
                        continue;
                    };
                    let body = match req.kind {
                        CodexRequestKind::UserInput { questions } => {
                            build_codex_user_input_answers(&questions, &selections)
                        }
                        CodexRequestKind::McpElicitation { fields, questions } => {
                            build_mcp_elicitation_response(&fields, &questions, &selections)
                        }
                        _ => json!({ "answers": {} }),
                    };
                    match proc.transport.respond(req.rpc_id, body) {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "model" => {
                    let model = params
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let effort = params
                        .get("effort")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string();
                    let invalid_model = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if !model.is_empty()
                            && !codex_model_is_available(&s.available_models, &model)
                        {
                            true
                        } else {
                            if !model.is_empty() {
                                s.current_model = Some(model.clone());
                            }
                            if !effort.is_empty() {
                                s.current_effort = Some(effort);
                            }
                            false
                        }
                    };
                    if invalid_model {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some(&format!("Unsupported Codex model: {model}")),
                        );
                        continue;
                    }
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "dismiss_notice" => {
                    let snap = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        if let Some(at) = params.get("detectedAt").and_then(Value::as_str) {
                            s.notices.close(at);
                        }
                        s.snapshot_json()
                    };
                    activity.sync();
                    ep.ack(id, true, snap, None);
                }
                "turn_options" => {
                    let snap = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.turn_options.apply(&params);
                        s.snapshot_json()
                    };
                    activity.sync();
                    ep.ack(id, true, snap, None);
                }
                "mode" => {
                    let mode = params
                        .get("mode")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let Some(level) = AcpApprovalLevel::parse(mode) else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some(&format!("Unsupported approval level: {mode}")),
                        );
                        continue;
                    };
                    if let Err(err) = apply_codex_approval_level(
                        &mut proc_opt,
                        &spawn_cfg,
                        &state,
                        &activity,
                        &child_pid,
                        &active_transport,
                        &process_gen,
                        level,
                    ) {
                        ep.ack(id, false, Value::Null, Some(&err));
                        continue;
                    }
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "steer" => {
                    let text = params
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let (is_working, tid_initial, turn_id) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.working, s.thread_id.clone(), s.active_turn_id.clone())
                    };
                    let input = vec![json!({ "type": "text", "text": text })];
                    if is_working {
                        if let (Some(proc), Some(tid_ref), Some(active_tid)) = (
                            proc_opt.as_ref(),
                            tid_initial.as_deref(),
                            turn_id.as_deref(),
                        ) {
                            if proc
                                .transport
                                .call(
                                    "turn/steer",
                                    json!({
                                        "threadId": tid_ref,
                                        "expectedTurnId": active_tid,
                                        "input": input,
                                    }),
                                    Duration::from_secs(10),
                                )
                                .is_ok()
                            {
                                ep.ack(id, true, json!({ "steered": true }), None);
                                continue;
                            }
                        }
                        interrupt_active_codex_turn(&proc_opt, &state);
                        if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                            if let Err(err) = restart_codex_process(
                                &mut proc_opt,
                                &spawn_cfg,
                                &state,
                                &activity,
                                &child_pid,
                                &active_transport,
                                &process_gen,
                                OpenReason::Maintenance,
                            ) {
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        }
                    }
                    // Apply any pending profile reload (from a mid-turn upgrade) or recover at
                    // the turn boundary before starting the next turn.
                    let need_reload = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        proc_opt.is_none() || s.pending_profile_reload || s.fatal_error.is_some()
                    };
                    if need_reload {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            open_failed(&err);
                            if first_open {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
                    let (
                        tid,
                        level,
                        use_cli_default,
                        read_only,
                        use_profile_sandbox,
                        roots,
                        model,
                        effort,
                    ) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.thread_id.clone(),
                            s.approval_level,
                            s.use_cli_default,
                            s.read_only,
                            s.deny_mode != CodexDenyMode::None,
                            s.writable_roots.clone(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    let Some(tid) = tid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex thread not initialized."),
                        );
                        continue;
                    };
                    if text.trim().eq_ignore_ascii_case("/compact") {
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.working = true;
                            s.compacting = true;
                            s.compacting_started_at = Some(now_iso_rfc3339());
                            s.last_turn_interrupted = false;
                            s.last_turn_stop_error = None;
                            s.last_error = None;
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.clear_live_turn_output();
                        }
                        activity.sync();
                        println!("\r\n[Codex Native] Compacting thread...");
                        let _ = std::io::stdout().flush();
                        match proc.transport.call(
                            "thread/compact/start",
                            json!({ "threadId": tid }),
                            CODEX_RPC_TIMEOUT,
                        ) {
                            Ok(_) => {
                                ep.ack(
                                    id,
                                    true,
                                    json!({ "accepted": true, "compacting": true, "sessionId": tid }),
                                    None,
                                );
                            }
                            Err(err) => {
                                {
                                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                    s.working = false;
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.last_turn_stop_error = Some("error".to_string());
                                    s.last_error = Some((None, err.clone()));
                                }
                                activity.sync();
                                ep.ack(id, false, Value::Null, Some(&err));
                            }
                        }
                        continue;
                    }
                    let mut turn_params = Map::new();
                    turn_params.insert("threadId".to_string(), json!(tid));
                    turn_params.insert("input".to_string(), Value::Array(input));
                    turn_params.insert("cwd".to_string(), json!(cwd));
                    if !(use_cli_default && !read_only) {
                        let (approval_policy, reviewer, sandbox_policy) =
                            codex_turn_policies(level, read_only, &roots);
                        turn_params.insert("approvalPolicy".to_string(), approval_policy);
                        turn_params.insert("approvalsReviewer".to_string(), json!(reviewer));
                        if !use_profile_sandbox {
                            turn_params.insert("sandboxPolicy".to_string(), sandbox_policy);
                        }
                    }
                    if let Some(m) = model.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("model".to_string(), json!(m));
                    }
                    if let Some(e) = effort.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("effort".to_string(), json!(e));
                    }
                    state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .turn_options
                        .add_to_turn(&mut turn_params, model.as_deref(), effort.as_deref());
                    match recovery::start(proc, &state, &activity, turn_params, false) {
                        Ok(()) => ep.ack(
                            id,
                            true,
                            json!({ "accepted": true, "sessionId": tid }),
                            None,
                        ),
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                // A restored host opens its conversation with the first message. A chat that comes
                // back to Codex asks for it at once, so a Codex that is signed out or can't start is
                // known before the chat leaves the agent it has (joined_chat/switch.rs).
                "open" => {
                    if proc_opt.is_none() {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            open_failed(&err);
                            if first_open {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    ep.ack(id, true, json!({ "opened": true }), None);
                }
                "rewind" => {
                    let message_id = params
                        .get("messageId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or_default()
                        .to_string();
                    if !message_id.is_empty() && proc_opt.is_none() {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            open_failed(&err);
                            if first_open {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    let Some(proc) = proc_opt.as_ref().filter(|_| !message_id.is_empty()) else {
                        ep.ack(id, false, Value::Null, Some("REWIND_NOT_FOUND"));
                        continue;
                    };
                    match rewind::rewind_codex_thread(&proc.transport, &state, &message_id) {
                        Ok(result) => {
                            activity.sync();
                            ep.ack(id, true, result, None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "send" => {
                    let text = params
                        .get("text")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let images: Vec<String> = params
                        .get("images")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if clear::is_clear_command(&text, &images) {
                        match clear::start_new_thread(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            Ok(result) => ep.ack(id, true, result, None),
                            Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                        }
                        continue;
                    }
                    let mut input = Vec::new();
                    let mut img_err = None;
                    for raw in &images {
                        match super::validate_acp_image_path(&gx_paths, raw) {
                            Ok((canonical, _)) => {
                                input.push(json!({
                                    "type": "localImage",
                                    "path": canonical.to_string_lossy().to_string(),
                                }));
                            }
                            Err(err) => {
                                img_err = Some(err);
                                break;
                            }
                        }
                    }
                    if let Some(err) = img_err {
                        ep.ack(id, false, Value::Null, Some(&err));
                        continue;
                    }
                    if !text.trim().is_empty() || input.is_empty() {
                        input.push(json!({
                            "type": "text",
                            "text": text,
                        }));
                    }
                    if !interrupt {
                        // Wait briefly if `turn/start` is still returning `active_turn_id`.
                        let wait_until = Instant::now() + Duration::from_secs(2);
                        while Instant::now() < wait_until {
                            let awaiting = {
                                let s = state.lock().unwrap_or_else(|p| p.into_inner());
                                s.working && s.awaiting_turn_start && s.active_turn_id.is_none()
                            };
                            if !awaiting {
                                break;
                            }
                            thread::sleep(Duration::from_millis(25));
                        }
                        let (is_working, has_pending, tid_mid, active_turn_id) = {
                            let s = state.lock().unwrap_or_else(|p| p.into_inner());
                            (
                                s.working,
                                !s.pending_requests.is_empty(),
                                s.thread_id.clone(),
                                s.active_turn_id.clone(),
                            )
                        };
                        if has_pending {
                            ep.ack(id, false, Value::Null, Some("ACP_AGENT_WAITING_INPUT"));
                            continue;
                        }
                        if is_working {
                            let steer_result = match (
                                proc_opt.as_ref(),
                                tid_mid.as_deref(),
                                active_turn_id.as_deref(),
                            ) {
                                (Some(proc), Some(tid_ref), Some(active_tid)) => {
                                    Some(proc.transport.call(
                                        "turn/steer",
                                        json!({
                                            "threadId": tid_ref,
                                            "expectedTurnId": active_tid,
                                            "input": input.clone(),
                                        }),
                                        Duration::from_secs(10),
                                    ))
                                }
                                _ => None,
                            };
                            match steer_result {
                                Some(Ok(_)) => {
                                    println!("\r\n[Codex Native] Steered active turn...");
                                    let _ = std::io::stdout().flush();
                                    ep.ack(
                                        id,
                                        true,
                                        json!({
                                            "accepted": true,
                                            "midTurn": true,
                                            "steered": true,
                                            "sessionId": tid_mid,
                                        }),
                                        None,
                                    );
                                    continue;
                                }
                                Some(Err(err)) => {
                                    // If the turn just completed as we called `turn/steer`, wait
                                    // briefly for `turn/completed` to settle and fall through to
                                    // `turn/start`; if the turn is still running, never cancel it.
                                    let settle_until = Instant::now() + Duration::from_millis(300);
                                    while Instant::now() < settle_until {
                                        if !state.lock().unwrap_or_else(|p| p.into_inner()).working
                                        {
                                            break;
                                        }
                                        thread::sleep(Duration::from_millis(25));
                                    }
                                    let (still_working, now_pending) = {
                                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                                        (s.working, !s.pending_requests.is_empty())
                                    };
                                    if now_pending {
                                        ep.ack(
                                            id,
                                            false,
                                            Value::Null,
                                            Some("ACP_AGENT_WAITING_INPUT"),
                                        );
                                        continue;
                                    }
                                    if still_working {
                                        eprintln!(
                                            "[Codex Native] Warning: turn/steer failed while turn active: {err}"
                                        );
                                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_BUSY"));
                                        continue;
                                    }
                                }
                                None => {
                                    if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_BUSY"));
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    let is_working = state.lock().unwrap_or_else(|p| p.into_inner()).working;
                    if is_working && interrupt {
                        // Interrupt-and-send ALWAYS calls `turn/interrupt` and waits for
                        // `turn/completed` (restarting app-server if it does not stop in time) so
                        // the new turn runs strictly under the current approval level and profile.
                        interrupt_active_codex_turn(&proc_opt, &state);
                        if state.lock().unwrap_or_else(|p| p.into_inner()).working {
                            if let Err(err) = restart_codex_process(
                                &mut proc_opt,
                                &spawn_cfg,
                                &state,
                                &activity,
                                &child_pid,
                                &active_transport,
                                &process_gen,
                                OpenReason::Maintenance,
                            ) {
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        }
                    }
                    // Apply any pending profile reload (from a mid-turn upgrade) or fail-closed
                    // recovery deterministically at the turn boundary before `turn/start`.
                    let need_reload = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        proc_opt.is_none() || s.pending_profile_reload || s.fatal_error.is_some()
                    };
                    if need_reload {
                        if let Err(err) = restart_codex_until_settled(
                            &mut proc_opt,
                            &spawn_cfg,
                            &state,
                            &activity,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            open_failed(&err);
                            if first_open {
                                break 'host;
                            }
                            continue;
                        }
                    }
                    let Some(proc) = proc_opt.as_ref() else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex process is not running."),
                        );
                        continue;
                    };
                    cancel_all_pending_codex(&proc.transport, &state);
                    let (
                        tid,
                        level,
                        use_cli_default,
                        read_only,
                        use_profile_sandbox,
                        roots,
                        model,
                        effort,
                    ) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.thread_id.clone(),
                            s.approval_level,
                            s.use_cli_default,
                            s.read_only,
                            s.deny_mode != CodexDenyMode::None,
                            s.writable_roots.clone(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    let Some(tid) = tid else {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex thread not initialized."),
                        );
                        continue;
                    };
                    if images.is_empty() && text.trim().eq_ignore_ascii_case("/compact") {
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            s.working = true;
                            s.compacting = true;
                            s.compacting_started_at = Some(now_iso_rfc3339());
                            s.last_turn_interrupted = false;
                            s.last_turn_stop_error = None;
                            s.last_error = None;
                            s.awaiting_turn_start = false;
                            s.active_turn_id = None;
                            s.clear_live_turn_output();
                        }
                        activity.sync();
                        println!("\r\n[Codex Native] Compacting thread...");
                        let _ = std::io::stdout().flush();
                        match proc.transport.call(
                            "thread/compact/start",
                            json!({ "threadId": tid }),
                            CODEX_RPC_TIMEOUT,
                        ) {
                            Ok(_) => {
                                ep.ack(
                                    id,
                                    true,
                                    json!({ "accepted": true, "compacting": true, "sessionId": tid }),
                                    None,
                                );
                            }
                            Err(err) => {
                                {
                                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                    s.working = false;
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.last_turn_stop_error = Some("error".to_string());
                                    s.last_error = Some((None, err.clone()));
                                }
                                activity.sync();
                                ep.ack(id, false, Value::Null, Some(&err));
                            }
                        }
                        continue;
                    }
                    let mut turn_params = Map::new();
                    turn_params.insert("threadId".to_string(), json!(tid));
                    turn_params.insert("input".to_string(), Value::Array(input));
                    turn_params.insert("cwd".to_string(), json!(cwd));
                    if !(use_cli_default && !read_only) {
                        let (approval_policy, reviewer, sandbox_policy) =
                            codex_turn_policies(level, read_only, &roots);
                        turn_params.insert("approvalPolicy".to_string(), approval_policy);
                        turn_params.insert("approvalsReviewer".to_string(), json!(reviewer));
                        if !use_profile_sandbox {
                            turn_params.insert("sandboxPolicy".to_string(), sandbox_policy);
                        }
                    }
                    if let Some(m) = model.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("model".to_string(), json!(m));
                    }
                    if let Some(e) = effort.as_deref().filter(|v| !v.is_empty()) {
                        turn_params.insert("effort".to_string(), json!(e));
                    }
                    state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .turn_options
                        .add_to_turn(&mut turn_params, model.as_deref(), effort.as_deref());
                    println!("\r\n[Codex Native] Turn started...");
                    let _ = std::io::stdout().flush();
                    match recovery::start(proc, &state, &activity, turn_params, false) {
                        Ok(()) => ep.ack(
                            id,
                            true,
                            json!({ "accepted": true, "sessionId": tid }),
                            None,
                        ),
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "switch_to_cli" => {
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let (is_working, has_pending, tid, turn_id, carry_model, carry_effort) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (
                            s.working,
                            !s.pending_requests.is_empty(),
                            s.thread_id.clone(),
                            s.active_turn_id.clone(),
                            s.current_model.clone(),
                            s.current_effort.clone(),
                        )
                    };
                    if (is_working || has_pending) && !interrupt {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Codex is working on a turn. Wait or interrupt before switching to Terminal."),
                        );
                        continue;
                    }
                    if let Some(proc) = proc_opt.as_ref() {
                        cancel_all_pending_codex(&proc.transport, &state);
                        if is_working {
                            state
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .last_turn_interrupted = true;
                            if let (Some(tid_ref), Some(turn_id_ref)) =
                                (tid.as_deref(), turn_id.as_deref())
                            {
                                let _ = proc.transport.call(
                                    "turn/interrupt",
                                    json!({ "threadId": tid_ref, "turnId": turn_id_ref }),
                                    Duration::from_secs(3),
                                );
                            }
                        }
                    }
                    shutting_down.store(true, Ordering::Release);
                    process_gen.fetch_add(1, Ordering::AcqRel);
                    if let Some(mut old) = proc_opt.take() {
                        stop_codex_gracefully(
                            &old.transport,
                            &mut old.child,
                            &mut old.lifetime,
                            &child_pid,
                        );
                    }
                    ep.ack(
                        id,
                        true,
                        json!({
                            "switched": true,
                            "nativeSessionId": tid,
                            "model": carry_model,
                            "effort": carry_effort,
                        }),
                        None,
                    );
                    ep.close_channel();
                    switch_to_cli_requested = true;
                    break;
                }
                other => {
                    ep.ack(
                        id,
                        false,
                        Value::Null,
                        Some(&format!("Unsupported Codex Native command: {other}")),
                    );
                }
            }
        }
    }

    if switch_to_cli_requested {
        drop(signal_guard);
        let (tid, approval_level, read_only, carry_model, carry_effort) = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            (
                s.thread_id.clone(),
                s.approval_level,
                s.read_only,
                s.current_model.clone(),
                s.current_effort.clone(),
            )
        };
        return exec_interactive_cli(
            spec,
            parsed.cli_command.as_deref(),
            tid.as_deref(),
            approval_level,
            read_only,
            &parsed.profile,
            Some(&cwd),
            carry_model.as_deref(),
            carry_effort.as_deref(),
        );
    }

    shutting_down.store(true, Ordering::Release);
    process_gen.fetch_add(1, Ordering::AcqRel);
    if let Some(mut old) = proc_opt.take() {
        stop_codex_gracefully(
            &old.transport,
            &mut old.child,
            &mut old.lifetime,
            &child_pid,
        );
    }
    if let Some(ep) = endpoint.as_ref() {
        ep.close_channel();
    }
    drop(signal_guard);
    0
}

#[cfg(test)]
mod codex_mcp_tests {
    use super::*;

    fn state() -> CodexState {
        CodexState::new(
            AcpApprovalLevel::FullAccess,
            false,
            false,
            CodexDenyMode::None,
            None,
            None,
            PathBuf::new(),
            vec![],
            None,
            None,
        )
    }

    fn approval(server: &str, tool: &str) -> Value {
        json!({
            "serverName": server, "mode": "form",
            "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": tool, "persist": ["session", "always"]},
            "requestedSchema": {"type": "object", "properties": {}}
        })
    }

    #[test]
    fn only_explicit_skip_accepts_app_and_gateway_tools() {
        for params in [
            approval("codex_apps", "github.merge_pull_request"),
            approval("ghostex-connectors", "COMPOSIO_MULTI_EXECUTE_TOOL"),
        ] {
            let mut s = state();
            assert!(skip_codex_mcp_approval(&s, &params));
            for level in [
                AcpApprovalLevel::Ask,
                AcpApprovalLevel::AutoEdits,
                AcpApprovalLevel::Auto,
            ] {
                s.approval_level = level;
                assert!(!skip_codex_mcp_approval(&s, &params));
            }
            s.approval_level = AcpApprovalLevel::FullAccess;
            s.use_cli_default = true;
            assert!(!skip_codex_mcp_approval(&s, &params));
            s.use_cli_default = false;
            s.read_only = true;
            assert!(!skip_codex_mcp_approval(&s, &params));
        }
    }

    #[test]
    fn skip_preserves_forms_sign_ins_and_unrecognized_requests() {
        let s = state();
        for (path, value) in [
            ("/mode", json!("url")),
            ("/_meta", Value::Null),
            ("/_meta/codex_approval_kind", json!("browser_auth")),
            ("/_meta/tool_name", json!("")),
            (
                "/requestedSchema/properties",
                json!({"answer": {"type":"string"}}),
            ),
        ] {
            let mut params = approval("codex_apps", "github.create_pull_request");
            *params.pointer_mut(path).unwrap() = value;
            assert!(!skip_codex_mcp_approval(&s, &params));
        }
        let mut params = approval("example", "tool");
        params["_meta"]["codex_requires_user_input"] = json!(true);
        assert!(!skip_codex_mcp_approval(&s, &params));
    }
}
