//! Bidirectional `claude --output-format stream-json --input-format stream-json --permission-prompt-tool=stdio`
//! driver for `ghostex acp-host --agent claude`.
//!
//! Runs Claude Code natively over NDJSON stdio with zero Node/Bun wrapper dependency, keeping
//! `cswap run <N> --share-history -- ...` wrappers intact, enforcing Ghostex's four live approval
//! levels (`Ask`, `Auto-edits`, `Auto`, `Full access`) with one-time `allow` decisions (never
//! sending `updatedPermissions`), handling `AskUserQuestion` and `ExitPlanMode` interactively,
//! streaming text/thinking/tool progress and context usage, surviving `gxserver` reloads inside
//! `zmx`, and supporting in-place Switch to Terminal (`claude --resume <id>`).

use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use serde_json::{json, Map, Value};

use super::approval::{
    canonicalize_writable_roots, classify_tool_call, evaluate_permission, AcpApprovalLevel,
    AcpPermissionOption, PermissionDecision, ToolCategory,
};
use super::claude_ask_rules::{check as check_ask_rules, shell_rules};
use super::claude_flagged::{
    decide as decide_claude_ask, read_stays_inside, ClaudeAsk, ClaudeAskDecision, ClaudeFlag,
    ShellFacts,
};
use super::claude_removal::scan as scan_removal;
use super::host::{
    append_bounded, end_live_segment, exec_interactive_cli, now_iso_rfc3339, now_ms,
    GxserverEndpoint, HostArgs, PendingPermission, SpoolWriter, TerminationSignalGuard,
    LIVE_STREAM_MAX_CHARS, POLL_RETRY_DELAY,
};
use super::spec::{
    build_acp_server_argv, build_ghostex_claude_settings_json, transcript_path_for_session,
    validated_ghostex_prompt_file, AcpAgentSpec,
};
use crate::model_switch_question;

/// How long the chat's Native host trusts gxserver's last answer on what it was handed to read.
const HANDED_READS_CACHE: Duration = Duration::from_secs(5);
const CLAUDE_CTRL_TIMEOUT: Duration = Duration::from_secs(30);
/// `get_settings` reads files already in Claude's memory; a Claude too busy to answer in this
/// time leaves the rules unknown, which asks more, never less.
const CLAUDE_SETTINGS_TIMEOUT: Duration = Duration::from_secs(5);
/// `initialize` waits longer than other control requests: on a loaded computer Claude Code can
/// take about a minute to boot (plugins, MCP servers, hooks) before it answers. A Claude that
/// exits answers at once (the reader drops pending requests), so this only stretches a slow boot.
const CLAUDE_INIT_TIMEOUT: Duration = Duration::from_secs(180);

#[path = "driver_claude_background_compaction.rs"]
mod background;
#[path = "driver_claude_model_switch.rs"]
mod model_switch;
#[path = "driver_claude_rewind.rs"]
mod rewind;

/// Whether Quick Compact is on (Settings > Extensions > Beta).
pub(super) fn background_compaction_enabled() -> bool {
    background::enabled()
}

/// Whether the user turned Quick Compact on themselves, rather than having it by default.
pub(super) fn background_compaction_saved_on() -> bool {
    background::saved_on()
}

struct ClaudeTransport {
    stdin: Mutex<Option<ChildStdin>>,
    next_id: AtomicU64,
    pending: Mutex<HashMap<String, mpsc::Sender<Value>>>,
    spool: Mutex<SpoolWriter>,
}

impl ClaudeTransport {
    fn new(stdin: ChildStdin, session_id: &str) -> Self {
        Self {
            stdin: Mutex::new(Some(stdin)),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(HashMap::new()),
            spool: Mutex::new(SpoolWriter::open(session_id)),
        }
    }

    fn write_json(&self, message: &Value) -> Result<(), String> {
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

    fn close_stdin(&self) {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        *guard = None;
    }

    fn send_control_request_no_wait(&self, request: Value) -> Result<(), String> {
        let req_id = format!("gx-{}", self.next_id.fetch_add(1, Ordering::Relaxed));
        let msg = json!({
            "type": "control_request",
            "request_id": req_id,
            "request": request,
        });
        self.write_json(&msg)
    }

    fn control_request(&self, request: Value, timeout: Duration) -> Result<Value, String> {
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

    fn control_respond_allow(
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

    fn control_respond_deny(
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
    fn control_respond_dialog(&self, request_id: &str, answer: Value) -> Result<(), String> {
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
    fn control_drop_request(&self, request: &PendingClaudeRequest, message: &str) {
        let tool_use_id = request.tool_use_id.as_deref();
        let _ = if model_switch_question::is_model_switch_id(tool_use_id) {
            self.control_respond_dialog(&request.request_id, model_switch_question::cancelled())
        } else {
            self.control_respond_deny(&request.request_id, message, false, tool_use_id)
        };
    }

    fn spool_event(&self, event: &Value) {
        if let Ok(mut spool) = self.spool.lock() {
            spool.append(event);
        }
    }
}

#[derive(Clone, Debug)]
struct PendingClaudeRequest {
    request_id: String,
    tool_name: String,
    summary: String,
    tool_use_id: Option<String>,
    raw_input: Value,
    reason: Option<String>,
    is_question: bool,
}

impl PendingClaudeRequest {
    fn to_ghostex_prompt(&self) -> Value {
        if self.is_question {
            let questions = self
                .raw_input
                .get("questions")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|q| {
                            let options = q
                                .get("options")
                                .and_then(Value::as_array)
                                .map(|opts| {
                                    opts.iter()
                                        .filter_map(|opt| match opt {
                                            Value::String(s) => Some(json!({ "label": s })),
                                            Value::Object(obj) => {
                                                let label = obj
                                                    .get("label")
                                                    .and_then(Value::as_str)
                                                    .unwrap_or_default();
                                                if label.is_empty() {
                                                    return None;
                                                }
                                                let mut item = json!({ "label": label });
                                                if let Some(desc) =
                                                    obj.get("description").and_then(Value::as_str)
                                                {
                                                    item["description"] = json!(desc);
                                                }
                                                Some(item)
                                            }
                                            _ => None,
                                        })
                                        .collect::<Vec<_>>()
                                })
                                .unwrap_or_default();
                            let mut asked = json!({
                                "question": q.get("question").and_then(Value::as_str).unwrap_or("Choose an option."),
                                "header": q.get("header").and_then(Value::as_str).unwrap_or("Question"),
                                "multiSelect": q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false),
                                "allowCustom": q.get("allowCustom").and_then(Value::as_bool).unwrap_or(true),
                                "options": options,
                            });
                            // The safety check card's main button (model_switch_question.rs).
                            if let Some(index) = q.get("recommended") {
                                asked["recommended"] = index.clone();
                            }
                            asked
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            return json!({
                "kind": "question",
                "toolUseId": self.tool_use_id,
                "questions": questions,
            });
        }
        let mut prompt = json!({
            "kind": "approval",
            "tool": self.tool_name,
            "summary": self.summary,
            "toolUseId": self.tool_use_id,
            "options": [
                { "optionId": "allow_once", "label": "Allow", "kind": "allow_once" },
                { "optionId": "reject_once", "label": "Deny", "kind": "reject_once" }
            ],
        });
        if let Some(reason) = self.reason.as_deref().filter(|s| !s.trim().is_empty()) {
            prompt["reason"] = json!(reason);
        }
        prompt
    }

    fn to_activity_permission(&self) -> PendingPermission {
        PendingPermission {
            rpc_id: Value::String(self.request_id.clone()),
            tool_name: self.tool_name.clone(),
            summary: self.summary.clone(),
            tool_use_id: self.tool_use_id.clone(),
            reason: self.reason.clone(),
            is_question: self.is_question,
            options: vec![
                AcpPermissionOption {
                    option_id: "allow_once".to_string(),
                    name: "Allow".to_string(),
                    kind: "allow_once".to_string(),
                },
                AcpPermissionOption {
                    option_id: "reject_once".to_string(),
                    name: "Deny".to_string(),
                    kind: "reject_once".to_string(),
                },
            ],
            custom_prompt_override: Some(self.to_ghostex_prompt()),
        }
    }
}

struct ClaudeState {
    native_session_id: Option<String>,
    working: bool,
    completed_turns: u64,
    last_turn_interrupted: bool,
    turn_interrupt_requested: bool,
    /// The user took back what a safety check stopped, so the error Claude ends that turn with is
    /// no news (model_switch_question.rs).
    safety_stop_taken_back: bool,
    last_turn_stop_error: Option<String>,
    /// The turn in flight was started by a message that begins with `/`.
    turn_is_command: bool,
    /// That command's turn ended without a model reply (CDXC:Notifications 2026-12-05 in
    /// agents/command_turns.rs).
    turn_ran_no_model: bool,
    last_auth_error: Option<String>,
    last_error: Option<(Option<String>, String)>,
    compacting: bool,
    compacting_started_at: Option<String>,
    active_turn_user_msg: Option<Value>,
    active_turn_auth_retried: bool,
    turn_saw_auth_error: Option<String>,
    turn_saw_api_error: Option<(Option<String>, String)>,
    pending_auth_retry: Option<Value>,
    approval_level: AcpApprovalLevel,
    explicit_approval_level: bool,
    read_only: bool,
    native_mode: String,
    cwd: PathBuf,
    writable_roots: Vec<PathBuf>,
    current_model: Option<String>,
    current_effort: Option<String>,
    available_models: Value,
    pending_requests: VecDeque<PendingClaudeRequest>,
    /// How often a safety check stopped this chat (model_switch_question.rs).
    safety_stops: u32,
    live_stream_text: String,
    live_stream_started_at: Option<String>,
    live_thought_text: String,
    live_thought_started_at: Option<String>,
    live_tool_label: Option<String>,
    live_tool_detail: Option<String>,
    live_tool_started_at: Option<String>,
    usage_used_tokens: Option<u64>,
    /// A resumed chat's size at its last reply, shown until Claude reports one (claude_last_size.rs).
    /// It decides nothing in here: it is what the chat had, not a reading of this process.
    resumed_size: Option<u64>,
    usage_window_size: Option<u64>,
    last_event_at_ms: i64,
    child_pid: u32,
    child_exited: bool,
    /// This chat's own channel to gxserver, for asking what its coordinator handed it to read.
    gxserver: Option<GxserverEndpoint>,
    /// The Claude ask rules for shell commands in force (`refresh_claude_ask_rules`); `None`
    /// until Claude says, and when it does not.
    shell_ask_rules: Option<Vec<String>>,
    /// Claude left `get_settings` unanswered until its time ran out.
    ask_rules_unanswered: bool,
    /// Row a rewind resumed Claude at, kept for every restart until the next turn finishes.
    resume_session_at: Option<String>,
    /// Id of the empty conversation a rewind to the first prompt started, until its first turn.
    fresh_session_id: Option<String>,
    /// Claude's guess at the user's next message after the last turn (`prompt_suggestion`), until
    /// the next turn starts (see [`PROMPT_SUGGESTION_ENV`]).
    prompt_suggestion: Option<String>,
    /// The summary prepared beside the chat (driver_claude_background_compaction.rs).
    background: background::BackgroundCompaction,
}

impl ClaudeState {
    fn new(
        explicit_approval_level: Option<AcpApprovalLevel>,
        read_only: bool,
        cwd: PathBuf,
        writable_roots: Vec<PathBuf>,
        initial_model: Option<String>,
        initial_effort: Option<String>,
    ) -> Self {
        let approval_level = if read_only {
            AcpApprovalLevel::Ask
        } else {
            explicit_approval_level.unwrap_or(AcpApprovalLevel::Ask)
        };
        // Until the first `result` reports the real window, a `[1m]` model starts at 1M.
        let initial_window = if initial_model
            .as_deref()
            .is_some_and(|m| m.trim().to_ascii_lowercase().ends_with("[1m]"))
        {
            1_000_000
        } else {
            200_000
        };
        Self {
            native_session_id: None,
            working: false,
            completed_turns: 0,
            last_turn_interrupted: false,
            turn_interrupt_requested: false,
            safety_stop_taken_back: false,
            last_turn_stop_error: None,
            turn_is_command: false,
            turn_ran_no_model: false,
            last_auth_error: None,
            last_error: None,
            compacting: false,
            compacting_started_at: None,
            active_turn_user_msg: None,
            active_turn_auth_retried: false,
            turn_saw_auth_error: None,
            turn_saw_api_error: None,
            pending_auth_retry: None,
            approval_level,
            explicit_approval_level: explicit_approval_level.is_some() || read_only,
            read_only,
            native_mode: if read_only { "plan" } else { "default" }.to_string(),
            cwd,
            writable_roots,
            current_model: initial_model,
            current_effort: initial_effort,
            available_models: Value::Array(Vec::new()),
            pending_requests: VecDeque::new(),
            safety_stops: 0,
            live_stream_text: String::new(),
            live_stream_started_at: None,
            live_thought_text: String::new(),
            live_thought_started_at: None,
            live_tool_label: None,
            live_tool_detail: None,
            live_tool_started_at: None,
            usage_used_tokens: None,
            resumed_size: None,
            usage_window_size: Some(initial_window),
            last_event_at_ms: now_ms(),
            child_pid: 0,
            child_exited: false,
            gxserver: None,
            shell_ask_rules: None,
            ask_rules_unanswered: false,
            resume_session_at: None,
            fresh_session_id: None,
            prompt_suggestion: None,
            background: background::BackgroundCompaction::default(),
        }
    }

    fn clear_live_turn_output(&mut self) {
        self.prompt_suggestion = None;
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
        let (used, window) = match (self.usage_used_tokens.filter(|u| *u > 0), self.resumed_size) {
            (Some(used), _) => (used, self.usage_window_size),
            (None, Some(used)) => (
                used,
                super::claude_last_size::window_for(used, self.current_model.as_deref()),
            ),
            (None, None) => return Value::Null,
        };
        let mut obj = Map::new();
        obj.insert("usedTokens".to_string(), json!(used));
        if let Some(size) = window.filter(|s| *s > 0) {
            obj.insert("windowSize".to_string(), json!(size));
            let pct = ((used as f64 / size as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as u32;
            obj.insert("usedPercentage".to_string(), json!(pct));
        }
        Value::Object(obj)
    }

    fn snapshot_json(&self) -> Value {
        let transcript_path = self
            .native_session_id
            .as_deref()
            .and_then(|id| transcript_path_for_session("claude", id))
            .map(|p| p.to_string_lossy().to_string());
        let last_error = self.last_error.as_ref().map(|(code, msg)| {
            json!({
                "code": code,
                "message": msg,
            })
        });
        json!({
            "family": "claude",
            "nativeSessionId": self.native_session_id,
            "working": self.working,
            "model": self.current_model,
            "effort": self.current_effort,
            "mode": self.approval_level.as_str(),
            "modeLabel": self.approval_level.label(),
            "approvalLevel": self.approval_level.as_str(),
            "nativeMode": self.native_mode,
            "nativeAutoActive": self.native_mode == "auto",
            "nativeAutoAvailable": true,
            "availableModels": self.available_models,
            "availableModes": [
                { "id": "default", "name": "Ask" },
                { "id": "auto", "name": "Auto" }
            ],
            "configOptions": [],
            "pendingPermission": self.pending_requests.front().map(|p| p.to_ghostex_prompt()),
            "pendingPermissionCount": self.pending_requests.len(),
            "liveActivity": self.live_activity_json(),
            "contextUsage": self.context_usage_json(),
            "promptSuggestion": self.prompt_suggestion,
            "lastEventAtMs": self.last_event_at_ms,
            "transcriptPath": transcript_path,
            "childPid": self.child_pid,
            "childExited": self.child_exited,
            "authError": self.last_auth_error,
            "lastError": last_error,
        })
    }
}

impl ClaudeState {
    /// Whether what Claude asked first waits for an answer; not the safety check card while its
    /// summary is being written (model_switch_question/handover.rs).
    fn waits_for_answer(&self) -> bool {
        self.pending_requests
            .front()
            .is_some_and(|request| model_switch_question::writing(&request.raw_input).is_none())
    }
}

/// Shows the open safety check card `card` at `stage`.
fn stage_question(
    state: &Mutex<ClaudeState>,
    card: &str,
    stage: model_switch_question::Stage,
) -> bool {
    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
    let Some(request) = s
        .pending_requests
        .iter_mut()
        .find(|request| request.tool_use_id.as_deref() == Some(card))
    else {
        return false;
    };
    let Some(input) = model_switch_question::at_stage(&request.raw_input, stage) else {
        return false;
    };
    request.raw_input = input;
    true
}

/// Ends the writing stage of `card` by itself when gxserver, which writes the summary, was
/// restarted meanwhile and never says how it ended.
fn give_up_writing_later(
    state: &Arc<Mutex<ClaudeState>>,
    activity: &ClaudeActivityReporter,
    card: &str,
) {
    let writing = |state: &Mutex<ClaudeState>, card: &str| {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.pending_requests
            .iter()
            .find(|request| request.tool_use_id.as_deref() == Some(card))
            .and_then(|request| model_switch_question::writing(&request.raw_input))
            .map(str::to_string)
    };
    let Some(this_one) = writing(state, card) else {
        return;
    };
    let (state, activity, card) = (state.clone(), activity.clone(), card.to_string());
    thread::spawn(move || {
        thread::sleep(model_switch_question::handover::GIVE_UP_AFTER);
        if writing(&state, &card).as_ref() == Some(&this_one)
            && stage_question(&state, &card, model_switch_question::Stage::SummaryFailed)
        {
            activity.sync();
        }
    });
}

#[derive(Clone)]
struct ClaudeActivityReporter {
    tx: Option<mpsc::Sender<()>>,
}

impl ClaudeActivityReporter {
    fn start(endpoint: Option<GxserverEndpoint>, state: Arc<Mutex<ClaudeState>>) -> Self {
        let Some(ep) = endpoint else {
            return Self { tx: None };
        };
        let (tx, rx) = mpsc::channel::<()>();
        thread::spawn(move || {
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let (act, sid, perm, interrupted, stop_error) = {
                    let s = state.lock().unwrap_or_else(|p| p.into_inner());
                    ep.no_model_turn
                        .store(s.turn_ran_no_model, Ordering::Relaxed);
                    let front = s
                        .pending_requests
                        .front()
                        .map(|p| p.to_activity_permission());
                    let act = if s.waits_for_answer() {
                        "attention"
                    } else if s.working || front.is_some() {
                        "working"
                    } else {
                        "idle"
                    };
                    (
                        act,
                        s.native_session_id.clone(),
                        front,
                        s.last_turn_interrupted,
                        s.last_turn_stop_error.clone(),
                    )
                };
                let mut ok = ep.report_activity_with_error(
                    "claude",
                    act,
                    sid.as_deref(),
                    None,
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
                            let (act, sid, perm, interrupted, stop_error) = {
                                let s = state.lock().unwrap_or_else(|p| p.into_inner());
                                ep.no_model_turn
                                    .store(s.turn_ran_no_model, Ordering::Relaxed);
                                let front = s
                                    .pending_requests
                                    .front()
                                    .map(|p| p.to_activity_permission());
                                let act = if s.waits_for_answer() {
                                    "attention"
                                } else if s.working || front.is_some() {
                                    "working"
                                } else {
                                    "idle"
                                };
                                (
                                    act,
                                    s.native_session_id.clone(),
                                    front,
                                    s.last_turn_interrupted,
                                    s.last_turn_stop_error.clone(),
                                )
                            };
                            ok = ep.report_activity_with_error(
                                "claude",
                                act,
                                sid.as_deref(),
                                None,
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

struct ClaudeExitGuard {
    state: Arc<Mutex<ClaudeState>>,
    turn_notify: Arc<Condvar>,
    process_gen: Arc<AtomicU64>,
    my_gen: u64,
}
impl Drop for ClaudeExitGuard {
    fn drop(&mut self) {
        if self.process_gen.load(Ordering::Acquire) != self.my_gen {
            return;
        }
        {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            s.child_exited = true;
            s.working = false;
            s.turn_interrupt_requested = false;
        }
        self.turn_notify.notify_all();
    }
}

struct ClaudeProcess {
    child: Child,
    lifetime: super::child_lifetime::ChildLifetime,
    transport: Arc<ClaudeTransport>,
}

fn extract_claude_message_text(msg: &Value) -> String {
    if let Some(text) = msg.get("result").and_then(Value::as_str) {
        if !text.trim().is_empty() {
            return text.trim().to_string();
        }
    }
    match msg.pointer("/message/content") {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

/// Whether a Claude `result` represents a normal interrupted turn rather than a failure.
///
/// `aborted_streaming` / `aborted_tools` mean the turn was stopped even under a `success`
/// envelope with `is_error: false`. When Ghostex itself interrupted the running turn (Stop,
/// Interrupt & Send, play on a queued message, or switch to Terminal), Claude Code can also
/// finish that turn with `subtype: "error_during_execution"` and `is_error: true` (without an
/// API error status or code); treat that as a normal interrupted end instead of an error.
fn claude_result_is_interrupted(
    terminal_reason: Option<&str>,
    subtype: Option<&str>,
    api_error_status: Option<u64>,
    result_error_code: Option<&str>,
    result_is_error: bool,
    turn_interrupt_requested: bool,
) -> bool {
    let reason_is_abort = terminal_reason.is_some_and(|reason| {
        let lower = reason.to_ascii_lowercase();
        lower.contains("abort") || lower.contains("interrupt") || lower.contains("cancel")
    });
    let subtype_is_abort = subtype.is_some_and(|sub| {
        let lower = sub.to_ascii_lowercase();
        lower.contains("interrupt") || lower.contains("cancel") || lower.contains("abort")
    });
    let interrupted_error_result = turn_interrupt_requested
        && api_error_status.is_none()
        && result_error_code.is_none()
        && (result_is_error
            || subtype.is_some_and(|sub| sub.eq_ignore_ascii_case("error_during_execution")));
    reason_is_abort || subtype_is_abort || interrupted_error_result
}

/// What a Claude `result`'s `terminal_reason` means when the turn ended without finishing, or
/// `None` for a normal end (`completed`, the abort reasons, or a reason this build does not know).
fn claude_terminal_reason_error(reason: &str) -> Option<&'static str> {
    const CONTEXT_FULL: &str = "This chat is full. Compact it or start a new chat to keep going.";
    Some(match reason {
        "api_error" => "Claude gave up after repeated API errors.",
        "malformed_tool_use_exhausted" => "Claude gave up after repeated malformed tool calls.",
        "budget_exhausted" => "Claude stopped: the turn's token budget ran out.",
        "structured_output_retry_exhausted" => {
            "Claude could not produce the requested structured output."
        }
        "tool_deferred_unavailable" => {
            "Claude could not resume a deferred tool call: the tool is no longer available."
        }
        "turn_setup_failed" => "Claude could not start the turn.",
        "blocking_limit" | "prompt_too_long" => CONTEXT_FULL,
        "rapid_refill_breaker" => {
            "This chat got long again right after compacting. Start a new chat to keep going."
        }
        "image_error" => "Claude stopped: an image in the conversation could not be processed.",
        "model_error" => "Claude stopped: the model returned an error.",
        _ => return None,
    })
}

/// The context window of the model the conversation runs on, from a `result`'s `modelUsage`.
///
/// `modelUsage` has one entry per model the process used in the turn, including small side calls
/// (a Haiku title or a web-fetch summary), in the order the process first used them. The entry
/// for the session's model wins (matched without the `[1m]` suffix); with no match, the largest
/// window, since side models never have a bigger one than the main model.
fn claude_main_context_window(
    model_usage: &serde_json::Map<String, Value>,
    current_model: Option<&str>,
) -> Option<u64> {
    let window = |entry: &Value| {
        entry
            .get("contextWindow")
            .and_then(Value::as_u64)
            .filter(|cw| *cw > 0)
    };
    let bare = |model: &str| {
        model
            .trim()
            .trim_end_matches("[1m]")
            .trim_end_matches("[1M]")
            .to_ascii_lowercase()
    };
    if let Some(current) = current_model.map(bare).filter(|m| !m.is_empty()) {
        if let Some(cw) = model_usage
            .iter()
            .find(|(model, _)| bare(model) == current)
            .and_then(|(_, entry)| window(entry))
        {
            return Some(cw);
        }
    }
    model_usage.values().filter_map(window).max()
}

fn is_claude_auth_error(error_code: Option<&str>, text: &str) -> bool {
    if error_code.is_some_and(|c| c.eq_ignore_ascii_case("authentication_failed")) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower.contains("failed to authenticate")
        || lower.contains("oauth session expired")
        || lower.contains("oauth token revoked")
        || lower.contains("please run /login")
        || (lower.contains("401") && lower.contains("authentication_error"))
}

/// Claude Code's words for a computer with no Claude login at all ("Not logged in · Please run
/// /login"), as opposed to a login that expired or was revoked.
///
/// CDXC:AgentProviders 2026-12-10 WHY: the restart-and-replay on an auth error is for a stale in-memory token while a fresh login is on disk. Claude has already recorded the turn when it answers, so the replay on the resumed conversation is a second identical user turn; with no login at all the restart cannot help, and the fresh-install smoke's first chat showed the message twice, each with "Not logged in". The sign-in card's own flow restarts the session once a login is saved (session_chat_account_sign_in.rs), so nothing is retyped then either.
fn claude_text_says_not_logged_in(text: &str) -> bool {
    text.to_ascii_lowercase().contains("not logged in")
}

/// Claude Code's words for a sign-in the server revoked ("OAuth token revoked", or the API's own
/// "OAuth token has been revoked"). The API answers it with a 403, like a refusal of access.
fn claude_text_says_token_revoked(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("token revoked") || lower.contains("token has been revoked")
}

fn claude_tool_kind(tool_name: &str) -> &'static str {
    match tool_name {
        "Read" | "Glob" | "Grep" | "LS" | "TaskList" | "TaskGet" | "TodoRead" => "read",
        "WebSearch" | "WebFetch" => "fetch",
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "edit",
        _ => "execute",
    }
}

/// Whether a read Claude flagged for being outside the project names only files Ghostex itself
/// gave this chat: its attachment folders, and what the chat's coordinator handed it.
///
/// A handed path is compared as gxserver stored it, already resolved when it was handed: a
/// folder that has since moved, or been replaced by a link to another place, simply stops
/// matching, because the read is resolved through that link and lands elsewhere. `cache` keeps
/// gxserver's answer for a few seconds, so a run of reads asks once.
fn handed_read(
    input: &Value,
    cwd: &Path,
    endpoint: Option<&GxserverEndpoint>,
    cache: &mut Option<(Instant, Vec<(PathBuf, bool)>)>,
) -> bool {
    let mut folders = super::allowed_acp_image_dirs(&crate::paths::get_gxserver_paths(None));
    if read_stays_inside(input, cwd, &folders, &[]) {
        return true;
    }
    let Some(endpoint) = endpoint else {
        return false;
    };
    let attachments = folders.len();
    let mut check = |grants: &[(PathBuf, bool)]| {
        folders.truncate(attachments);
        let mut files = Vec::new();
        for (path, is_folder) in grants {
            if *is_folder {
                folders.push(path.clone());
            } else {
                files.push(path.clone());
            }
        }
        read_stays_inside(input, cwd, &folders, &files)
    };
    if let Some((at, grants)) = cache.as_ref() {
        if at.elapsed() < HANDED_READS_CACHE {
            // A miss on an answer more than a second old asks again: a brief may just have come.
            if check(grants) || at.elapsed() < Duration::from_secs(1) {
                return check(grants);
            }
        }
    }
    let grants = endpoint.read_grants("claude");
    let handed = check(&grants);
    *cache = Some((Instant::now(), grants));
    handed
}

fn claude_tool_summary(tool_name: &str, input: &Value) -> String {
    if tool_name == "ExitPlanMode" {
        return "Approve plan and start implementing".to_string();
    }
    [
        "command",
        "file_path",
        "path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "description",
    ]
    .iter()
    .find_map(|k| input.get(*k).and_then(Value::as_str))
    .map(str::trim)
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .unwrap_or_else(|| tool_name.to_string())
}

fn synthetic_acp_params_for_claude(tool_name: &str, input: &Value) -> Value {
    let kind = claude_tool_kind(tool_name);
    let mut locations = Vec::new();
    for key in ["file_path", "path", "notebook_path"] {
        if let Some(path) = input
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            locations.push(json!({ "path": path }));
        }
    }
    json!({
        "toolCall": {
            "name": tool_name,
            "kind": kind,
            "rawInput": input,
            "locations": locations,
        }
    })
}

fn build_ask_user_answers(raw_input: &Value, selections: &[Value]) -> Option<Value> {
    let questions = raw_input.get("questions").and_then(Value::as_array)?;
    let mut answers = Map::new();
    for (idx, q) in questions.iter().enumerate() {
        let q_text = q
            .get("question")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if q_text.is_empty() {
            continue;
        }
        let Some(sel) = selections.get(idx) else {
            continue;
        };
        let mut chosen = Vec::new();
        let options = q.get("options").and_then(Value::as_array);
        if let Some(indices) = sel.get("indices").and_then(Value::as_array) {
            for i in indices.iter().filter_map(Value::as_u64) {
                if let Some(label) = options.and_then(|arr| arr.get(i as usize)).and_then(|opt| {
                    opt.as_str()
                        .or_else(|| opt.get("label").and_then(Value::as_str))
                }) {
                    chosen.push(label.to_string());
                }
            }
        }
        if let Some(other) = sel
            .get("other")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            chosen.push(other.to_string());
        }
        if !chosen.is_empty() {
            answers.insert(q_text.to_string(), json!(chosen.join(", ")));
        }
    }
    if answers.is_empty() {
        return None;
    }
    let mut updated = raw_input.as_object().cloned().unwrap_or_default();
    updated.insert("answers".to_string(), Value::Object(answers));
    Some(Value::Object(updated))
}

fn build_claude_user_content(
    paths: &crate::paths::GxserverPaths,
    text: &str,
    image_paths: &[String],
) -> Result<Vec<Value>, String> {
    let mut content = Vec::new();
    for raw in image_paths {
        let (bytes, mime) = super::read_validated_acp_image(paths, raw)?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        content.push(json!({
            "type": "image",
            "source": {
                "type": "base64",
                "media_type": mime,
                "data": encoded,
            }
        }));
    }
    if !text.trim().is_empty() || content.is_empty() {
        content.push(json!({
            "type": "text",
            "text": text,
        }));
    }
    Ok(content)
}

/// Map Claude Code's reported native `permissionMode` / `current_permission_mode` to Ghostex's
/// chat mode picker approval level.
fn claude_native_mode_to_approval_level(native_mode: &str) -> AcpApprovalLevel {
    match native_mode.trim().to_ascii_lowercase().as_str() {
        "auto" => AcpApprovalLevel::Auto,
        "acceptedits" | "accept-edits" | "auto-edits" | "accept_edits" => {
            AcpApprovalLevel::AutoEdits
        }
        "bypasspermissions" | "bypass" | "full-access" | "yolo" => AcpApprovalLevel::FullAccess,
        _ => AcpApprovalLevel::Ask,
    }
}

fn claude_native_mode_is_elevated(native_mode: &str) -> bool {
    matches!(
        native_mode.trim().to_ascii_lowercase().as_str(),
        "auto" | "acceptedits" | "accept-edits" | "bypasspermissions" | "bypass"
    )
}

fn apply_claude_approval_level(
    transport: &ClaudeTransport,
    state: &Mutex<ClaudeState>,
    mode_sync_lock: &Mutex<()>,
    target_level: AcpApprovalLevel,
    leave_read_only: bool,
) -> Result<(), String> {
    let _mode_guard = mode_sync_lock.lock().unwrap_or_else(|p| p.into_inner());
    // Keep Claude in `"plan"` while a `--read-only` thread stays at `Ask`, in `"default"` for
    // Ask / Auto-edits / Full access so `can_use_tool` always routes through Ghostex's allow-once
    // policy (`acp/approval.rs`) and AskUserQuestion / ExitPlanMode always prompt the user, and
    // in Claude's native `"auto"` mode only for `Auto`.
    let (current_native, effective_read_only) = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        let ro = if leave_read_only || target_level != AcpApprovalLevel::Ask {
            false
        } else {
            s.read_only
        };
        (s.native_mode.clone(), ro)
    };
    let desired_native = match target_level {
        AcpApprovalLevel::Auto => "auto",
        AcpApprovalLevel::Ask if effective_read_only => "plan",
        AcpApprovalLevel::Ask | AcpApprovalLevel::AutoEdits | AcpApprovalLevel::FullAccess => {
            "default"
        }
    };
    if current_native == desired_native {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.approval_level = target_level;
        s.explicit_approval_level = true;
        s.read_only = effective_read_only;
        return Ok(());
    }
    match transport.control_request(
        json!({
            "subtype": "set_permission_mode",
            "mode": desired_native,
        }),
        CLAUDE_CTRL_TIMEOUT,
    ) {
        Ok(_) => {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.approval_level = target_level;
            s.explicit_approval_level = true;
            s.read_only = effective_read_only;
            s.native_mode = desired_native.to_string();
            Ok(())
        }
        Err(err) => {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if claude_native_mode_is_elevated(&current_native) && desired_native != current_native {
                return Err(format!(
                    "Could not leave Claude's {current_native} mode: {err}"
                ));
            }
            // Entering native Auto failed (e.g. account/model doesn't support Auto): stay safely
            // on `"default"` (Ask-equivalent) while recording the requested level.
            s.approval_level = target_level;
            s.explicit_approval_level = true;
            s.read_only = effective_read_only;
            Ok(())
        }
    }
}

/// Asks Claude which ask rules are in force and keeps those for shell commands.
///
/// At Full permissions Ghostex approves what Claude's bypass mode would run, and bypass mode
/// still asks when one of the user's ask rules matches. Inside a compound command Claude sends
/// that request without naming the rule (acp/claude_removal.rs), so Ghostex checks each part of
/// the command against the rules itself (acp/claude_ask_rules.rs). `get_settings` answers with
/// the rules of every settings file and flag merged (Claude Code 2.1.332); an older Claude Code
/// that does not know the request leaves this `None`. Never called from the output reader: it
/// waits for that thread to deliver the answer.
fn refresh_claude_ask_rules(transport: &ClaudeTransport, state: &Mutex<ClaudeState>) {
    // A Claude that let the request run out once is not asked again: each turn would start that
    // much later. One that refuses it answers at once and costs nothing.
    if state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .ask_rules_unanswered
    {
        return;
    }
    let asked = Instant::now();
    let answer = transport.control_request(
        json!({ "subtype": "get_settings" }),
        CLAUDE_SETTINGS_TIMEOUT,
    );
    if answer.is_err() && asked.elapsed() >= CLAUDE_SETTINGS_TIMEOUT {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.ask_rules_unanswered = true;
        s.shell_ask_rules = None;
        return;
    }
    let rules = answer.ok().and_then(|response| {
        response.get("effective").map(|effective| {
            effective
                .pointer("/permissions/ask")
                .and_then(Value::as_array)
                .map(|rules| shell_rules(rules.iter().filter_map(Value::as_str)))
                .unwrap_or_default()
        })
    });
    state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .shell_ask_rules = rules;
}

fn cancel_all_pending_claude(transport: &ClaudeTransport, state: &Mutex<ClaudeState>) {
    let drained: Vec<PendingClaudeRequest> = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.safety_stop_taken_back = s.working
            && s.pending_requests.iter().any(|request| {
                model_switch_question::is_model_switch_id(request.tool_use_id.as_deref())
            });
        s.pending_requests.drain(..).collect()
    };
    for req in drained {
        transport.control_drop_request(&req, "Cancelled by user.");
    }
}

fn stop_claude_gracefully(
    transport: &ClaudeTransport,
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

#[allow(clippy::too_many_arguments)]
/// CDXC:SessionChat 2026-12-03 DECISION:
/// User (build page Q5820 "faint", Q5821 ["claude"]; note: "Keep in mind all care about is native chat no need support this for terminal based"): after a reply, a Native chat shows the agent's guess at the next message as faint text in the empty chat box, Tab puts it in the box and Esc dismisses it, for Claude only (Codex would need an extra request per reply). Native Claude asks Claude Code for it with `--prompt-suggestions true`, and it arrives as a `prompt_suggestion` message after each `result`. Claude Code also drops it when the account's `promptSuggestionEnabled` setting is false, so this variable turns it on for the Claude Ghostex starts in Native chats only; Terminal-based chats are left alone.
/// Since Q5936 Ghostex's own switch decides, on or off, whatever the account's setting says
/// (CDXC:SessionChat 2026-12-03 DECISION in server/src/agents/claude_prompt_suggestions.rs).
/// SEE-ALSO: `promptSuggestion` in server/src/session_chat_options/detection.rs, packages/gx-chat-core/src/composer/next_message.rs.
const PROMPT_SUGGESTION_ENV: &str = "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION";

/// What starts a Native Claude: its program, flags and extra environment. The live chat and its
/// background compaction copy (driver_claude_background_compaction.rs) start from the same flags,
/// so the copy reads the same tools and settings and its summary hits the chat's prompt cache.
struct ClaudeLaunch {
    acp_envs: Vec<(String, String)>,
    prog: String,
    argv: Vec<String>,
    prompt_suggestions: bool,
    suggestions_on: bool,
    /// The level to enforce once Claude is up; always Ask for a `--read-only` chat.
    explicit_approval_level: Option<AcpApprovalLevel>,
}

#[allow(clippy::too_many_arguments)]
fn claude_launch(
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    resume_session_id: Option<&str>,
    fork_session: bool,
    model: Option<&str>,
    effort: Option<&str>,
    read_only: bool,
    explicit_approval_level: Option<AcpApprovalLevel>,
    state: &Arc<Mutex<ClaudeState>>,
) -> Result<ClaudeLaunch, String> {
    let Some((acp_envs, prog, mut argv)) =
        build_acp_server_argv(spec, parsed.cli_command.as_deref(), &parsed.profile)
    else {
        return Err("Invalid Claude Native command.".to_string());
    };
    let explicit_approval_level = if read_only {
        Some(AcpApprovalLevel::Ask)
    } else {
        explicit_approval_level
    };
    // Only pass `--permission-mode` when Ghostex is enforcing `--read-only` (`plan`) or an
    // explicit approval level (`default`, then synced to `auto` if requested). Under Keep default
    // (`explicit_approval_level == None`), omit `--permission-mode` so Claude resolves its own
    // `permissions.defaultMode` across ~/.claude/settings.json, project, local, and managed files.
    if read_only {
        argv.push("--permission-mode".to_string());
        argv.push("plan".to_string());
    } else if explicit_approval_level.is_some() {
        argv.push("--permission-mode".to_string());
        argv.push("default".to_string());
    }
    // The extra folders of the owner's own command (claude_add_dirs.rs), one flag each so the
    // next flag ends its list.
    let home = crate::resume_lookup::home_dir();
    let (add_dirs, skipped_add_dirs) = super::claude_add_dirs::resolve(
        &parsed.profile.claude_add_dirs,
        Path::new(cwd),
        home.is_absolute().then_some(home.as_path()),
    );
    for folder in &skipped_add_dirs {
        println!("\r\n[Claude Native] Skipped --add-dir {folder}: not a folder on this computer, or the whole computer or home folder.");
    }
    for folder in add_dirs {
        argv.push("--add-dir".to_string());
        argv.push(folder.to_string_lossy().into_owned());
    }
    // Synthesize Ghostex's own `--settings` JSON strictly from server-generated fields (never
    // from untrusted command strings, never containing hooks, command helpers, or allow rules).
    if let Some(settings_json) = build_ghostex_claude_settings_json(
        &parsed.profile,
        &acp_envs,
        Some(cwd),
        effort,
        false,
        true,
    ) {
        argv.push("--settings".to_string());
        argv.push(settings_json);
    }
    if let Some(prompt_file) =
        validated_ghostex_prompt_file(parsed.profile.append_system_prompt_file.as_deref())
    {
        argv.push("--append-system-prompt-file".to_string());
        argv.push(prompt_file);
    }
    if let Some(resume_id) = resume_session_id.map(str::trim).filter(|s| !s.is_empty()) {
        argv.extend(rewind::claude_resume_flags(state, resume_id));
        if fork_session {
            argv.push("--fork-session".to_string());
        }
    }
    if let Some(model) = model
        .map(str::trim)
        .filter(|s| !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(s))
    {
        argv.push("--model".to_string());
        argv.push(model.to_string());
    }
    if let Some(effort) = effort.map(str::trim).filter(|s| !s.is_empty()) {
        argv.push("--effort".to_string());
        argv.push(effort.to_string());
    }
    let v2_coordinator = crate::coordinators::launched_as_v2_coordinator();
    if let Some(flag) =
        super::claude_chrome::native_chrome_flag(&parsed.profile, &prog, v2_coordinator)
    {
        argv.push(flag.to_string());
    }
    let suggestions_on = crate::agents::claude_prompt_suggestions::enabled();
    let prompt_suggestions =
        suggestions_on && super::claude_chrome::claude_cli_supports_prompt_suggestions(Some(&prog));
    if prompt_suggestions {
        // The value is required: a bare flag takes the next argument as its value.
        argv.push("--prompt-suggestions".to_string());
        argv.push("true".to_string());
    }
    // A coordinator's Claude starts without its own question tool or built-in subagent/workflow
    // tools: questions go to Needs you and delegated work goes to Ghostex worker threads
    // (CDXC:Coordinators 2026-12-03 & 2026-12-09 in coordinators/question_ping.rs). Coordinator v2
    // also trims the post-compaction floor via `--setting-sources user`, `--strict-mcp-config`,
    // and the slim `--tools` whitelist while preserving Ghostex connectors and `/compact` (Q1094).
    if v2_coordinator {
        if super::claude_chrome::claude_cli_supports_setting_sources(Some(&prog)) {
            argv.push("--setting-sources".to_string());
            argv.push("user".to_string());
        }
        if super::claude_chrome::claude_cli_supports_strict_mcp_config(Some(&prog)) {
            argv.push("--strict-mcp-config".to_string());
        }
        if super::claude_chrome::claude_cli_supports_tools(Some(&prog)) {
            argv.push("--tools".to_string());
            argv.push(crate::coordinators::CLAUDE_V2_COORDINATOR_TOOLS.to_string());
        }
        argv.push("--disallowedTools".to_string());
        argv.push(crate::coordinators::CLAUDE_V2_COORDINATOR_DISALLOWED_TOOLS.to_string());
    } else if crate::coordinators::launched_as_coordinator() {
        argv.push("--disallowedTools".to_string());
        argv.push(crate::coordinators::CLAUDE_COORDINATOR_DISALLOWED_TOOLS.to_string());
    }
    // Last: `--mcp-config` and `--allowedTools` each take several values.
    argv.extend(crate::connectors::native_connector_tool_args("claude"));
    Ok(ClaudeLaunch {
        acp_envs,
        prog,
        argv,
        prompt_suggestions,
        suggestions_on,
        explicit_approval_level,
    })
}

fn spawn_and_init_claude(
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    spool_session_id: &str,
    record_target: Option<&super::child_lifetime::ChildRecordTarget>,
    resume_session_id: Option<&str>,
    fork_session: bool,
    model: Option<&str>,
    effort: Option<&str>,
    read_only: bool,
    explicit_approval_level: Option<AcpApprovalLevel>,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    activity: &ClaudeActivityReporter,
    mode_sync_lock: &Arc<Mutex<()>>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    my_gen: u64,
) -> Result<ClaudeProcess, String> {
    let ClaudeLaunch {
        acp_envs,
        prog,
        mut argv,
        prompt_suggestions,
        suggestions_on,
        explicit_approval_level,
    } = claude_launch(
        spec,
        parsed,
        cwd,
        resume_session_id,
        fork_session,
        model,
        effort,
        read_only,
        explicit_approval_level,
        state,
    )?;

    let quick_compact_folder = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let rewound = s.resume_session_at.is_some() || s.fresh_session_id.is_some();
        // Background shells and agents end with the Claude that ran them.
        s.background.starting(rewound);
        background::add_plugin(&mut s.background, &prog, &mut argv)
    };

    let mut command = Command::new(&prog);
    if let Some(folder) = &quick_compact_folder {
        command.env(super::claude_in_place_compaction::FOLDER_ENV, folder);
    }
    // A resumed session's first request otherwise goes out before its MCP servers connect, and
    // Claude Code tells the agent they disconnected. A value the user or the command set wins.
    let resuming = resume_session_id.is_some_and(|id| !id.trim().is_empty());
    if resuming
        && std::env::var_os("MCP_CONNECTION_NONBLOCKING").is_none()
        && !acp_envs
            .iter()
            .any(|(key, _)| key == "MCP_CONNECTION_NONBLOCKING")
    {
        command.env("MCP_CONNECTION_NONBLOCKING", "0");
    }
    if prompt_suggestions {
        command.env(PROMPT_SUGGESTION_ENV, "1");
    } else if !suggestions_on {
        // Off in Ghostex: off whatever the account's own `promptSuggestionEnabled` says.
        command.env(PROMPT_SUGGESTION_ENV, "false");
    }
    let mut child = super::child_lifetime::end_with_host(&mut command)
        .env_remove(super::channel::ACP_CHANNEL_SECRET_ENV)
        .env_remove("CLAUDECODE")
        .envs(acp_envs)
        .args(&argv)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("Failed to start `{prog} {}`: {err}", argv.join(" ")))?;
    let mut lifetime = super::child_lifetime::ChildLifetime::attach(&child, record_target);
    child_pid.store(child.id(), Ordering::Release);
    state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = child.id();
    let Some(stdin) = child.stdin.take() else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        child_pid.store(0, Ordering::Release);
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        return Err("Claude child stdin unavailable.".to_string());
    };
    let Some(stdout) = child.stdout.take() else {
        super::child_lifetime::force_kill_child(&mut child);
        lifetime.cleanup();
        child_pid.store(0, Ordering::Release);
        state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
        return Err("Claude child stdout unavailable.".to_string());
    };
    let stderr = child.stderr.take();
    let transport = Arc::new(ClaudeTransport::new(stdin, spool_session_id));
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = Some(transport.clone());

    let stderr_head: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    if let Some(stderr) = stderr {
        let t_err = transport.clone();
        let head = stderr_head.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    t_err.spool_event(&json!({ "stderr": trimmed }));
                    super::startup_error::record_stderr_head_line(&head, trimmed);
                }
            }
        });
    }

    // Stdout NDJSON reader loop scoped to `my_gen`.
    {
        let t_out = transport.clone();
        let st_out = state.clone();
        let turn_notify_out = turn_notify.clone();
        let act_out = activity.clone();
        let mode_lock_out = mode_sync_lock.clone();
        let target_out = record_target.cloned();
        let grants_out = state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .gxserver
            .clone();
        let mut grants_cache: Option<(Instant, Vec<(PathBuf, bool)>)> = None;
        let gen_out = process_gen.clone();
        thread::spawn(move || {
            let _exit_guard = ClaudeExitGuard {
                state: st_out.clone(),
                turn_notify: turn_notify_out.clone(),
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
                    t_out.spool_event(&msg);
                    super::screen_input::watch(&msg);
                    if gen_out.load(Ordering::Acquire) != my_gen {
                        return;
                    }
                    /*
                    CDXC:SessionIdentity 2026-12-03 WHY:
                    A fresh Claude prints its conversation id only once the first message reaches it, after the turn's `working` report already went out without one, and with Full permissions (or a turn without tools) nothing else reports until Stop. gxserver then had no transcript for the whole first turn, so the chat showed only the sent message and, after 30 s, called it "Not confirmed" (seen on Windows, a 69 s turn). Report the id the moment it is learned or changes.
                    */
                    let learned_session_id = {
                        let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                        s.last_event_at_ms = now_ms();
                        match msg
                            .get("session_id")
                            .and_then(Value::as_str)
                            .filter(|v| !v.is_empty())
                        {
                            Some(sid) if s.native_session_id.as_deref() != Some(sid) => {
                                s.native_session_id = Some(sid.to_string());
                                true
                            }
                            _ => false,
                        }
                    };
                    if learned_session_id {
                        act_out.sync();
                    }

                    let msg_type = msg.get("type").and_then(Value::as_str).unwrap_or_default();
                    /*
                    CDXC:AgentProviders 2026-11-28 WHY:
                    GitHub #791: a sub-agent's frames come on the lead's stream with
                    `parent_tool_use_id` set to the Agent call that started it (recorded with Claude
                    Code 2.1.332: whole `assistant` and `user` rows interleaved with the lead's own
                    turn, for foreground and background agents alike). Read as the lead's, they
                    swapped the chat's model for the sub-agent's, moved the context meter to the
                    sub-agent's context, and a sub-agent's API error failed the lead's turn; a build
                    that also forwards sub-agent `stream_event`s would stream its text into the
                    lead's live message. Only the lead's own frames feed the live state; the
                    sub-agent's text reaches the chat through its own transcript (the Subagents card
                    and viewer). Its permission requests are `control_request`s and still surface.
                    */
                    if matches!(msg_type, "stream_event" | "assistant")
                        && msg
                            .get("parent_tool_use_id")
                            .and_then(Value::as_str)
                            .is_some_and(|id| !id.is_empty())
                    {
                        return;
                    }
                    match msg_type {
                        "control_response" => {
                            if let Some(req_id) =
                                msg.pointer("/response/request_id").and_then(Value::as_str)
                            {
                                if let Some(tx) = t_out
                                    .pending
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .remove(req_id)
                                {
                                    let _ = tx.send(msg);
                                }
                            }
                        }
                        "control_request" => {
                            let req_id = msg
                                .get("request_id")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string();
                            let req = msg.get("request").unwrap_or(&Value::Null);
                            let subtype = req
                                .get("subtype")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            if subtype == "can_use_tool" {
                                let tool_name = req
                                    .get("tool_name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("Tool")
                                    .to_string();
                                let input = req.get("input").cloned().unwrap_or(json!({}));
                                let tool_use_id = req
                                    .get("tool_use_id")
                                    .and_then(Value::as_str)
                                    .map(str::to_string);
                                let is_question = tool_name == "AskUserQuestion";
                                let is_plan_exit = tool_name == "ExitPlanMode";
                                let summary = claude_tool_summary(&tool_name, &input);

                                let mut reason = None;
                                if !is_question && !is_plan_exit {
                                    let (level, roots, cwd, native_bypass, shell_ask_rules) = {
                                        let s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        (
                                            s.approval_level,
                                            s.writable_roots.clone(),
                                            s.cwd.clone(),
                                            claude_native_mode_to_approval_level(&s.native_mode)
                                                == AcpApprovalLevel::FullAccess,
                                            s.shell_ask_rules.clone(),
                                        )
                                    };
                                    let synthetic =
                                        synthetic_acp_params_for_claude(&tool_name, &input);
                                    let opts = vec![
                                        AcpPermissionOption {
                                            option_id: "allow_once".to_string(),
                                            name: "Allow".to_string(),
                                            kind: "allow_once".to_string(),
                                        },
                                        AcpPermissionOption {
                                            option_id: "reject_once".to_string(),
                                            name: "Deny".to_string(),
                                            kind: "reject_once".to_string(),
                                        },
                                    ];
                                    let level_approves = matches!(
                                        evaluate_permission(level, &synthetic, &opts, &roots, &cwd,),
                                        PermissionDecision::AutoApprove { .. }
                                    );
                                    // What Claude itself flagged is asked or refused whatever
                                    // the level approves (claude_flagged.rs).
                                    let is_read =
                                        classify_tool_call(&synthetic) == ToolCategory::ReadOnly;
                                    let ask = ClaudeAsk::from_request(req);
                                    // A tool that runs a command; Ghostex's own reading of the
                                    // command is for a POSIX shell (claude_removal.rs).
                                    let command = input
                                        .get("command")
                                        .and_then(Value::as_str)
                                        .filter(|_| !is_read);
                                    let flag = ask.flag(command.is_some());
                                    let shell =
                                        command.filter(|_| tool_name == "Bash").map(|command| {
                                            let home = crate::resume_lookup::home_dir();
                                            ShellFacts {
                                                removal: scan_removal(
                                                    command,
                                                    &cwd,
                                                    home.is_absolute().then_some(home.as_path()),
                                                ),
                                                ask_rules: shell_ask_rules
                                                    .as_deref()
                                                    .map(|rules| check_ask_rules(command, rules)),
                                            }
                                        });
                                    // A file Ghostex itself gave this chat is read without
                                    // a card: one the user attached, or what its coordinator
                                    // handed it with its brief. Looked up per flagged read: the
                                    // folders appear with the first attachment, and a brief can
                                    // come with any message.
                                    let ghostex_file = is_read
                                        && flag == ClaudeFlag::OutsideFolders
                                        && handed_read(
                                            &input,
                                            &cwd,
                                            grants_out.as_ref(),
                                            &mut grants_cache,
                                        );
                                    match decide_claude_ask(
                                        level,
                                        native_bypass,
                                        flag,
                                        &ask,
                                        is_read,
                                        ghostex_file,
                                        level_approves,
                                        shell.as_ref(),
                                    ) {
                                        ClaudeAskDecision::Approve => {
                                            println!(
                                                "\r\n[Claude Native] Auto-approved ({}): {} ({})",
                                                level.label(),
                                                tool_name,
                                                summary
                                            );
                                            let _ = std::io::stdout().flush();
                                            let _ = t_out.control_respond_allow(
                                                &req_id,
                                                input,
                                                tool_use_id.as_deref(),
                                            );
                                            return;
                                        }
                                        ClaudeAskDecision::Refuse { message } => {
                                            println!(
                                                "\r\n[Claude Native] Refused ({}), stopped by Claude's safety check: {} ({})",
                                                level.label(),
                                                tool_name,
                                                summary
                                            );
                                            let _ = std::io::stdout().flush();
                                            let _ = t_out.control_respond_deny(
                                                &req_id,
                                                &message,
                                                false,
                                                tool_use_id.as_deref(),
                                            );
                                            return;
                                        }
                                        ClaudeAskDecision::Ask { note } => {
                                            reason = note;
                                        }
                                    }
                                }
                                println!(
                                    "\r\n[Claude Native] Waiting for {}: {} ({})",
                                    if is_question {
                                        "question answer"
                                    } else {
                                        "approval"
                                    },
                                    tool_name,
                                    summary
                                );
                                let _ = std::io::stdout().flush();
                                let pending = PendingClaudeRequest {
                                    request_id: req_id,
                                    tool_name,
                                    summary,
                                    tool_use_id,
                                    raw_input: input,
                                    reason,
                                    is_question,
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
                            } else if let Some(input) = (subtype == "request_user_dialog"
                                && req.get("dialog_kind").and_then(Value::as_str)
                                    == Some(model_switch_question::DIALOG_KIND))
                            .then(|| req.get("payload"))
                            .flatten()
                            .and_then(|payload| {
                                let (again, chat) = {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.safety_stops += 1;
                                    (s.safety_stops > 1, s.native_session_id.clone())
                                };
                                let part = chat.and_then(|id| {
                                    model_switch_question::take_back::part_to_take_back(&id)
                                });
                                model_switch_question::card_input(payload, again, part.as_ref())
                            }) {
                                println!(
                                    "\r\n[Claude Native] A safety check stopped Claude. Waiting for the user to carry on with another model or stop."
                                );
                                let _ = std::io::stdout().flush();
                                let pending = PendingClaudeRequest {
                                    tool_use_id: Some(model_switch_question::tool_use_id(&req_id)),
                                    request_id: req_id,
                                    tool_name: "AskUserQuestion".to_string(),
                                    summary: String::new(),
                                    raw_input: input,
                                    reason: None,
                                    is_question: true,
                                };
                                st_out
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .pending_requests
                                    .push_back(pending);
                                act_out.sync();
                            } else if subtype == "elicitation" {
                                // An MCP server asked for input Native chat cannot show yet.
                                // Cancel it (the server goes on without the answer) instead of
                                // failing the request, which Claude Code reports as an error in
                                // the tool call.
                                let _ = t_out.write_json(&json!({
                                    "type": "control_response",
                                    "response": {
                                        "subtype": "success",
                                        "request_id": req_id,
                                        "response": { "action": "cancel" },
                                    }
                                }));
                            } else {
                                let _ = t_out.write_json(&json!({
                                    "type": "control_response",
                                    "response": {
                                        "subtype": "error",
                                        "request_id": req_id,
                                        "error": format!("Unsupported control request: {subtype}"),
                                    }
                                }));
                            }
                        }
                        // Claude took back something it asked.
                        "control_cancel_request" => {
                            let withdrawn = msg.get("request_id").and_then(Value::as_str);
                            let changed = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let before = s.pending_requests.len();
                                s.pending_requests
                                    .retain(|p| Some(p.request_id.as_str()) != withdrawn);
                                s.pending_requests.len() != before
                            };
                            if changed {
                                act_out.sync();
                            }
                        }
                        "rate_limit_event" => super::live_rate_limits::claude_event(&msg),
                        "system" => {
                            let subtype = msg.get("subtype").and_then(Value::as_str);
                            if subtype == Some("init") {
                                let _mode_guard =
                                    mode_lock_out.lock().unwrap_or_else(|p| p.into_inner());
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(model) = msg
                                    .get("model")
                                    .and_then(Value::as_str)
                                    .filter(|m| {
                                        !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                                    })
                                {
                                    let preserved =
                                        crate::agent_model_catalog::preserve_claude_1m_context(
                                            s.current_model.as_deref(),
                                            model,
                                            s.usage_window_size,
                                        );
                                    if s.current_model.as_deref() != Some(preserved.as_str()) {
                                        super::options_changed::notify();
                                    }
                                    s.current_model = Some(preserved);
                                }
                                if let Some(pm) = msg
                                    .get("permissionMode")
                                    .and_then(Value::as_str)
                                    .filter(|m| !m.is_empty())
                                {
                                    s.native_mode = pm.to_string();
                                    if !s.explicit_approval_level {
                                        s.approval_level = claude_native_mode_to_approval_level(pm);
                                    }
                                }
                            } else if subtype == Some("status") {
                                // Claude reports its permission mode on `system/status` too
                                // (a mode it switched by itself, such as leaving plan mode).
                                // Without this, `native_mode` goes stale and
                                // `apply_claude_approval_level` can skip a needed
                                // `set_permission_mode`, leaving Claude in a looser mode than
                                // the chat's approval level. No `mode_sync_lock` here: the sync
                                // holds it while it waits for this reader to deliver the
                                // `set_permission_mode` reply, and Claude may report the new
                                // mode on a status line first.
                                if let Some(pm) = msg
                                    .get("permissionMode")
                                    .and_then(Value::as_str)
                                    .filter(|m| !m.is_empty())
                                {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.native_mode = pm.to_string();
                                    if !s.explicit_approval_level {
                                        s.approval_level = claude_native_mode_to_approval_level(pm);
                                    }
                                }
                                let status = msg.get("status").and_then(Value::as_str);
                                if status == Some("requesting") {
                                    // When a mid-turn `user` message arrives just as a reply finishes
                                    // without another tool call, Claude emits `result` for turn 1 and
                                    // immediately begins a follow-up turn with `system/status: requesting`.
                                    // Track that follow-up turn so its `result` is not ignored and live
                                    // activity stays `working` until it finishes.
                                    let started = {
                                        let mut s =
                                            st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        s.compacting = false;
                                        s.compacting_started_at = None;
                                        if !s.working {
                                            s.working = true;
                                            s.last_turn_interrupted = false;
                                            s.turn_interrupt_requested = false;
                                            s.turn_is_command = false;
                                            s.turn_ran_no_model = false;
                                            s.last_turn_stop_error = None;
                                            s.last_auth_error = None;
                                            s.last_error = None;
                                            s.turn_saw_auth_error = None;
                                            s.turn_saw_api_error = None;
                                            s.clear_live_turn_output();
                                            true
                                        } else {
                                            false
                                        }
                                    };
                                    if started {
                                        act_out.sync();
                                    }
                                } else if status == Some("compacting") {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.compacting = true;
                                    if s.compacting_started_at.is_none() {
                                        s.compacting_started_at = Some(now_iso_rfc3339());
                                    }
                                } else {
                                    let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                }
                            } else if subtype == Some("compact_boundary") {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.compacting = false;
                                s.compacting_started_at = None;
                                // A subagent's own compaction names the call that started it.
                                if msg.get("parent_tool_use_id").is_none_or(Value::is_null) {
                                    s.resumed_size = None;
                                    let used = s.usage_used_tokens;
                                    background::report_compaction(
                                        s.background.compacted(used),
                                        &msg["compact_metadata"],
                                        target_out.as_ref(),
                                        msg.get("uuid").and_then(Value::as_str),
                                    );
                                }
                            } else if let Some(change) = msg.as_object().and_then(
                                crate::session_chat_claude_model_change::claude_model_change,
                            ) {
                                // Claude moved the chat to another model after a refusal: the chat
                                // box names it now, not only once a reply from it has landed.
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                let model = crate::agent_model_catalog::preserve_claude_1m_context(
                                    s.current_model.as_deref(),
                                    &change.to,
                                    s.usage_window_size,
                                );
                                if s.current_model.as_deref() != Some(model.as_str()) {
                                    s.current_model = Some(model);
                                    super::options_changed::notify();
                                }
                            } else if subtype == Some("background_tasks_changed") {
                                let running = msg
                                    .get("tasks")
                                    .and_then(Value::as_array)
                                    .map_or(0, Vec::len);
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                s.background.running_tasks = running;
                            }
                        }
                        "stream_event" => {
                            let ev = msg.get("event").unwrap_or(&Value::Null);
                            let ev_type =
                                ev.get("type").and_then(Value::as_str).unwrap_or_default();
                            match ev_type {
                                "content_block_delta" => {
                                    let delta = ev.get("delta").unwrap_or(&Value::Null);
                                    let dtype = delta
                                        .get("type")
                                        .and_then(Value::as_str)
                                        .unwrap_or_default();
                                    if dtype == "text_delta" {
                                        if let Some(text) =
                                            delta.get("text").and_then(Value::as_str)
                                        {
                                            let mut s =
                                                st_out.lock().unwrap_or_else(|p| p.into_inner());
                                            if s.live_stream_started_at.is_none() {
                                                s.live_stream_started_at = Some(now_iso_rfc3339());
                                            }
                                            append_bounded(
                                                &mut s.live_stream_text,
                                                text,
                                                LIVE_STREAM_MAX_CHARS,
                                            );
                                            s.live_tool_label = None;
                                            s.live_tool_detail = None;
                                            s.live_tool_started_at = None;
                                        }
                                    } else if dtype == "thinking_delta" {
                                        if let Some(thinking) =
                                            delta.get("thinking").and_then(Value::as_str)
                                        {
                                            let mut s =
                                                st_out.lock().unwrap_or_else(|p| p.into_inner());
                                            if s.live_thought_started_at.is_none() {
                                                s.live_thought_started_at = Some(now_iso_rfc3339());
                                            }
                                            append_bounded(
                                                &mut s.live_thought_text,
                                                thinking,
                                                LIVE_STREAM_MAX_CHARS,
                                            );
                                        }
                                    }
                                }
                                "content_block_start" => {
                                    let cb = ev.get("content_block").unwrap_or(&Value::Null);
                                    if cb.get("type").and_then(Value::as_str) == Some("tool_use") {
                                        if let Some(name) = cb.get("name").and_then(Value::as_str) {
                                            let mut s =
                                                st_out.lock().unwrap_or_else(|p| p.into_inner());
                                            end_live_segment!(s);
                                            s.live_tool_label = Some(name.to_string());
                                            s.live_tool_started_at = Some(now_iso_rfc3339());
                                        }
                                    }
                                }
                                "message_start" => {
                                    let started = {
                                        let mut s =
                                            st_out.lock().unwrap_or_else(|p| p.into_inner());
                                        // Each API response is a message of its own in the
                                        // transcript; the live message starts over with it.
                                        end_live_segment!(s);
                                        let flipped = if !s.working && !s.last_turn_interrupted {
                                            s.working = true;
                                            s.turn_is_command = false;
                                            s.turn_ran_no_model = false;
                                            s.turn_interrupt_requested = false;
                                            s.last_turn_stop_error = None;
                                            s.last_auth_error = None;
                                            s.last_error = None;
                                            s.turn_saw_auth_error = None;
                                            s.turn_saw_api_error = None;
                                            true
                                        } else {
                                            false
                                        };
                                        if let Some(usage) = ev.pointer("/message/usage") {
                                            let used = usage
                                                .get("input_tokens")
                                                .and_then(Value::as_u64)
                                                .unwrap_or(0)
                                                + usage
                                                    .get("cache_read_input_tokens")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0)
                                                + usage
                                                    .get("cache_creation_input_tokens")
                                                    .and_then(Value::as_u64)
                                                    .unwrap_or(0);
                                            if used > 0 {
                                                s.usage_used_tokens = Some(used);
                                            }
                                        }
                                        flipped
                                    };
                                    if started {
                                        act_out.sync();
                                    }
                                }
                                _ => {}
                            }
                        }
                        "assistant" => {
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            let options_before =
                                (s.current_model.clone(), s.current_effort.clone());
                            if let Some(model) = msg
                                .pointer("/message/model")
                                .and_then(Value::as_str)
                                .filter(|m| {
                                    *m != "<synthetic>"
                                        && !ghostex_gx_chat_core::menus::catalog::is_placeholder_model_value(m)
                                })
                            {
                                let preserved =
                                    crate::agent_model_catalog::preserve_claude_1m_context(
                                        s.current_model.as_deref(),
                                        model,
                                        s.usage_window_size,
                                    );
                                s.current_model = Some(preserved);
                            }
                            // A typed `/model` is confirmed only by this synthetic reply; the
                            // turn's `init` named the model from before it (model_switch.rs).
                            if let Some(switch) = model_switch::switched(
                                s.current_model.as_deref(),
                                s.usage_window_size,
                                &msg,
                            ) {
                                s.current_model = Some(switch.model);
                                if let Some(effort) = switch.effort {
                                    s.current_effort = Some(effort);
                                }
                            }
                            if (s.current_model.clone(), s.current_effort.clone()) != options_before
                            {
                                super::options_changed::notify();
                            }
                            if let Some(usage) = msg.pointer("/message/usage") {
                                let used = usage
                                    .get("input_tokens")
                                    .and_then(Value::as_u64)
                                    .unwrap_or(0)
                                    + usage
                                        .get("cache_read_input_tokens")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0)
                                    + usage
                                        .get("cache_creation_input_tokens")
                                        .and_then(Value::as_u64)
                                        .unwrap_or(0);
                                if used > 0 {
                                    s.usage_used_tokens = Some(used);
                                }
                            }
                            let err_code = msg
                                .get("error")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|c| !c.is_empty())
                                .map(str::to_string);
                            // CDXC:AgentProviders 2026-11-26 WHY: GitHub #770: `isApiErrorMessage`
                            // is a transcript field; Claude Code's stream-json `assistant` row
                            // carries only `error` (`rate_limit`, `server_error`, ...), so a weekly
                            // limit's code was dropped and the turn read as a generic failure.
                            // `max_output_tokens` is left out: Claude Code continues past it.
                            if msg.get("isApiErrorMessage").and_then(Value::as_bool) == Some(true)
                                || err_code
                                    .as_deref()
                                    .is_some_and(|code| code != "max_output_tokens")
                            {
                                let err_text = extract_claude_message_text(&msg);
                                if is_claude_auth_error(err_code.as_deref(), &err_text) {
                                    s.turn_saw_auth_error = Some(if err_text.is_empty() {
                                        "Failed to authenticate: OAuth session expired.".to_string()
                                    } else {
                                        err_text
                                    });
                                } else if !err_text.is_empty() || err_code.is_some() {
                                    s.turn_saw_api_error = Some((
                                        err_code,
                                        if err_text.is_empty() {
                                            "Claude API call failed.".to_string()
                                        } else {
                                            err_text
                                        },
                                    ));
                                }
                            }
                        }
                        "prompt_suggestion" => {
                            let suggestion = msg
                                .get("suggestion")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|text| !text.is_empty())
                                .map(str::to_string);
                            let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                            // A guess that lands after the next turn started is stale.
                            if !s.working && suggestion.is_some() {
                                s.prompt_suggestion = suggestion;
                                drop(s);
                                act_out.sync();
                            }
                        }
                        "result" => {
                            // Deterministic 1:1 turn correlation: `abort` and `send(interrupt)`
                            // never write a new `user` turn until the previous turn's `result`
                            // has arrived or the old process has been replaced by a new `my_gen`.
                            let (ignored, orphaned, retrying_auth): (
                                bool,
                                Vec<PendingClaudeRequest>,
                                bool,
                            ) = {
                                let mut s = st_out.lock().unwrap_or_else(|p| p.into_inner());
                                rewind::forget_rewind_resume_point(&mut s);
                                if let Some(cw) = msg
                                    .get("modelUsage")
                                    .and_then(Value::as_object)
                                    .and_then(|usage| {
                                        claude_main_context_window(
                                            usage,
                                            s.current_model.as_deref(),
                                        )
                                    })
                                {
                                    s.usage_window_size = Some(cw);
                                }
                                let turn_interrupt_requested = if s.working {
                                    std::mem::take(&mut s.turn_interrupt_requested)
                                } else {
                                    false
                                };
                                let terminal_reason =
                                    msg.get("terminal_reason").and_then(Value::as_str);
                                let api_error_status =
                                    msg.get("api_error_status").and_then(Value::as_u64);
                                let result_subtype = msg.get("subtype").and_then(Value::as_str);
                                let result_is_error =
                                    msg.get("is_error").and_then(Value::as_bool) == Some(true);
                                let result_text = extract_claude_message_text(&msg);
                                let result_error_code = msg
                                    .get("error")
                                    .and_then(Value::as_str)
                                    .map(str::trim)
                                    .filter(|c| !c.is_empty())
                                    .map(str::to_string);
                                let result_interrupted =
                                    std::mem::take(&mut s.safety_stop_taken_back)
                                        || claude_result_is_interrupted(
                                            terminal_reason,
                                            result_subtype,
                                            api_error_status,
                                            result_error_code.as_deref(),
                                            result_is_error,
                                            turn_interrupt_requested,
                                        );
                                let saw_auth_error = s.turn_saw_auth_error.take();
                                let saw_api_error = s.turn_saw_api_error.take();
                                // Claude Code labels a 403 `authentication_failed` too, but signing
                                // in again cannot grant access the account lacks: show Claude's
                                // own text as an API error instead of restarting and asking the
                                // user to sign in. A revoked sign-in is the one 403 that signing
                                // in again does fix, so it keeps the sign-in path.
                                let permission_denied = !result_interrupted
                                    && api_error_status == Some(403)
                                    && !claude_text_says_token_revoked(&result_text)
                                    && !saw_auth_error
                                        .as_deref()
                                        .is_some_and(claude_text_says_token_revoked);
                                let denied_text = permission_denied.then(|| {
                                    if !result_text.is_empty() {
                                        result_text.clone()
                                    } else {
                                        saw_auth_error.clone().unwrap_or_else(|| {
                                            "Claude's API refused this request (403).".to_string()
                                        })
                                    }
                                });
                                let auth_error_text = if result_interrupted || permission_denied {
                                    None
                                } else {
                                    saw_auth_error
                                }
                                .or_else(|| {
                                    (!permission_denied
                                        && !result_interrupted
                                        && result_is_error
                                        && is_claude_auth_error(
                                            result_error_code.as_deref(),
                                            &result_text,
                                        ))
                                    .then(|| {
                                        if result_text.is_empty() {
                                            "Failed to authenticate: OAuth session expired."
                                                .to_string()
                                        } else {
                                            result_text.clone()
                                        }
                                    })
                                });
                                let api_error = if result_interrupted {
                                    None
                                } else {
                                    saw_api_error
                                        .or_else(|| {
                                            denied_text.map(|text| {
                                                (Some("api_error_403".to_string()), text)
                                            })
                                        })
                                        .or_else(|| {
                                            (result_is_error && auth_error_text.is_none()).then(
                                                || {
                                                    (
                                                        result_error_code,
                                                        if result_text.is_empty() {
                                                            "Claude API call failed.".to_string()
                                                        } else {
                                                            result_text.clone()
                                                        },
                                                    )
                                                },
                                            )
                                        })
                                        .or_else(|| {
                                            // Claude can end a turn it could not finish under a
                                            // `success` envelope with `is_error: false`; its
                                            // `terminal_reason` says so.
                                            if auth_error_text.is_some() {
                                                return None;
                                            }
                                            let reason = terminal_reason?;
                                            claude_terminal_reason_error(reason).map(|text| {
                                                (Some(reason.to_string()), text.to_string())
                                            })
                                        })
                                };
                                if !s.working {
                                    (true, Vec::new(), false)
                                } else if let Some(auth_err) = auth_error_text {
                                    if !s.active_turn_auth_retried
                                        && s.active_turn_user_msg.is_some()
                                        && !claude_text_says_not_logged_in(&auth_err)
                                    {
                                        // Long-running Claude hosts can hold a stale in-memory
                                        // OAuth token even while cswap/disk holds a fresh one.
                                        // Restart the Claude subprocess once and replay this turn
                                        // silently before surfacing a sign-in error.
                                        s.active_turn_auth_retried = true;
                                        s.pending_auth_retry = s.active_turn_user_msg.take();
                                        s.compacting = false;
                                        s.compacting_started_at = None;
                                        s.clear_live_turn_output();
                                        (false, s.pending_requests.drain(..).collect(), true)
                                    } else {
                                        s.working = false;
                                        s.completed_turns = s.completed_turns.wrapping_add(1);
                                        s.compacting = false;
                                        s.compacting_started_at = None;
                                        s.active_turn_user_msg = None;
                                        s.last_auth_error = Some(auth_err);
                                        s.last_error = None;
                                        s.last_turn_stop_error =
                                            Some("authentication_failed".to_string());
                                        s.clear_live_turn_output();
                                        (false, s.pending_requests.drain(..).collect(), false)
                                    }
                                } else if let Some((code, err_text)) = api_error {
                                    s.working = false;
                                    s.completed_turns = s.completed_turns.wrapping_add(1);
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.active_turn_user_msg = None;
                                    s.last_auth_error = None;
                                    s.last_turn_stop_error =
                                        Some(code.clone().unwrap_or_else(|| "unknown".to_string()));
                                    s.last_error = Some((code, err_text));
                                    s.clear_live_turn_output();
                                    (false, s.pending_requests.drain(..).collect(), false)
                                } else {
                                    s.working = false;
                                    s.completed_turns = s.completed_turns.wrapping_add(1);
                                    s.compacting = false;
                                    s.compacting_started_at = None;
                                    s.active_turn_user_msg = None;
                                    s.active_turn_auth_retried = false;
                                    s.last_auth_error = None;
                                    s.last_error = None;
                                    s.last_turn_stop_error = None;
                                    if result_interrupted {
                                        s.last_turn_interrupted = true;
                                    }
                                    // Claude counts no turns for a command it answers itself
                                    // (`/compact`, `/clear`, `/context`).
                                    s.turn_ran_no_model = s.turn_is_command
                                        && msg.get("num_turns").and_then(Value::as_u64) == Some(0);
                                    s.clear_live_turn_output();
                                    (false, s.pending_requests.drain(..).collect(), false)
                                }
                            };
                            if !ignored && !retrying_auth {
                                turn_notify_out.notify_all();
                            }
                            if ignored {
                                return;
                            }
                            for req in orphaned {
                                t_out.control_drop_request(&req, "Turn ended.");
                            }
                            if retrying_auth {
                                println!(
                                    "[Claude Native] OAuth error on turn; restarting Claude once to refresh credentials..."
                                );
                                let _ = std::io::stdout().flush();
                                return;
                            }
                            println!("[Claude Native] Turn finished.");
                            let _ = std::io::stdout().flush();
                            act_out.sync();
                        }
                        _ => {}
                    }
                }));
                if res.is_err() {
                    eprintln!("[Claude Native] Warning: recovered from panic in stdout reader.");
                }
            }
            // stdout closed (Claude exited) or this process generation was replaced: no
            // control response can come any more, so every waiting request returns at once
            // instead of waiting out its timeout.
            t_out
                .pending
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
        });
    }

    // 1. Initialize Claude control protocol.
    let mut resolved_default_to_apply: Option<String> = None;
    let init_permission_mode: Option<String> = match transport.control_request(
        json!({
            "subtype": "initialize",
            "supportedDialogKinds": [model_switch_question::DIALOG_KIND],
        }),
        CLAUDE_INIT_TIMEOUT,
    ) {
        Ok(init_resp) => {
            use ghostex_gx_chat_core::menus::catalog::{
                family_and_version, is_placeholder_model_label, is_placeholder_model_value,
            };
            let reported_mode = init_resp
                .get("current_permission_mode")
                .or_else(|| init_resp.get("permissionMode"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .map(str::to_string);
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(models) = init_resp.get("models").and_then(Value::as_array) {
                // Capture what Claude's "default" alias resolves to, but never emit the
                // "Default (recommended)" alias row itself into `availableModels`.
                let mut default_resolved: Option<String> = None;
                let mut mapped: Vec<Value> = Vec::new();
                for m in models {
                    let raw_val = m.get("value").and_then(Value::as_str).unwrap_or_default();
                    let raw_name = m
                        .get("displayName")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let resolved_id = m
                        .get("resolvedModel")
                        .and_then(Value::as_str)
                        .filter(|v| !is_placeholder_model_value(v));
                    if is_placeholder_model_value(raw_val) || is_placeholder_model_label(raw_name) {
                        if default_resolved.is_none() {
                            default_resolved = resolved_id.map(str::to_string);
                        }
                        continue;
                    }
                    let Some(id) = resolved_id
                        .or_else(|| (!is_placeholder_model_value(raw_val)).then_some(raw_val))
                    else {
                        continue;
                    };
                    // Prefer the versioned model name from description ("Opus 5.5 · ...") or
                    // transcript normalization over bare "Opus", and never a placeholder.
                    let desc_name = m
                        .get("description")
                        .and_then(Value::as_str)
                        .and_then(|d| d.split(" · ").next())
                        .map(str::trim)
                        .filter(|d| {
                            !d.is_empty() && !is_placeholder_model_label(d) && d.len() <= 40
                        });
                    let parsed_name =
                        crate::session_chat_options::claude_transcript_model_choice(id)
                            .map(|c| c.label)
                            .filter(|l| !is_placeholder_model_label(l));
                    let name = parsed_name
                        .or_else(|| desc_name.map(str::to_string))
                        .or_else(|| {
                            (!is_placeholder_model_label(raw_name)).then(|| raw_name.to_string())
                        })
                        .unwrap_or_else(|| id.to_string());
                    if mapped
                        .iter()
                        .any(|existing| existing.get("modelId").and_then(Value::as_str) == Some(id))
                    {
                        continue;
                    }
                    mapped.push(json!({
                        "modelId": id,
                        "name": name,
                        "supportedEffortLevels": m.get("supportedEffortLevels").cloned().unwrap_or(json!([])),
                    }));
                }
                let needs_model = s
                    .current_model
                    .as_deref()
                    .is_none_or(is_placeholder_model_value);
                if needs_model {
                    // Pick the newest Opus from the reported list; else what "default" resolved
                    // to; else the first concrete model; else the catalog default.
                    let newest_opus = mapped
                        .iter()
                        .filter_map(|entry| {
                            let id = entry.get("modelId").and_then(Value::as_str)?;
                            let name = entry.get("name").and_then(Value::as_str).unwrap_or(id);
                            let (fam, ver) =
                                family_and_version(name).or_else(|| family_and_version(id))?;
                            let words: Vec<&str> = fam.split_whitespace().collect();
                            words.contains(&"opus").then_some((id.to_string(), ver))
                        })
                        .max_by(|a, b| a.1.cmp(&b.1))
                        .map(|(id, _)| id);
                    let chosen = newest_opus
                        .or(default_resolved)
                        .or_else(|| {
                            mapped
                                .first()
                                .and_then(|m| m.get("modelId"))
                                .and_then(Value::as_str)
                                .map(str::to_string)
                        })
                        .or_else(|| {
                            crate::agent_model_catalog::preferred_default_model("claude")
                                .map(|(v, _, _)| v)
                        });
                    if let Some(chosen) = chosen {
                        s.current_model = Some(chosen.clone());
                        resolved_default_to_apply = Some(chosen);
                    }
                }
                if s.current_effort.is_none() {
                    if let Some((_, _, Some(default_effort))) =
                        crate::agent_model_catalog::resolve_acp_model(
                            "claude",
                            s.current_model.as_deref(),
                            None,
                            Some(&mapped),
                        )
                    {
                        s.current_effort = Some(default_effort);
                    }
                }
                s.available_models = Value::Array(mapped);
            }
            reported_mode
        }
        Err(err) => {
            // Bump generation before stopping so the reader's `ClaudeExitGuard` does not mark
            // `child_exited = true` and tear down `acp-host` when a retry (e.g. turn-1 fresh
            // restart) can still recover.
            process_gen.fetch_add(1, Ordering::AcqRel);
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            state.lock().unwrap_or_else(|p| p.into_inner()).child_pid = 0;
            let exited = child.try_wait().ok().flatten();
            stop_claude_gracefully(&transport, &mut child, &mut lifetime, child_pid);
            return Err(super::startup_error::startup_failure_message(
                "Claude Native",
                &err,
                exited,
                &stderr_head,
            ));
        }
    };
    if let Some(chosen_model) = resolved_default_to_apply {
        let _ = transport.control_request(
            json!({ "subtype": "set_model", "model": chosen_model }),
            CLAUDE_CTRL_TIMEOUT,
        );
    }

    refresh_claude_ask_rules(&transport, state);

    // 2. Sync approval level. When Ghostex enforces an explicit level (or `--read-only`), Claude
    // started in `"plan"` or `"default"` and we apply `target_level` (e.g. `set_permission_mode:
    // "auto"`). Under Keep default (`explicit_approval_level == None`), Claude resolved its own
    // `permissions.defaultMode` and reported it in `initialize.current_permission_mode`; keep it
    // untouched and mirror it into `approval_level` so the chat mode picker matches reality.
    if let Some(target_level) = explicit_approval_level {
        {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.native_mode = init_permission_mode
                .unwrap_or_else(|| if read_only { "plan" } else { "default" }.to_string());
        }
        if let Err(err) =
            apply_claude_approval_level(&transport, state, mode_sync_lock, target_level, false)
        {
            eprintln!("[Claude Native] Warning: could not sync approval level: {err}");
        }
    } else {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let reported = init_permission_mode.unwrap_or_else(|| "default".to_string());
        s.approval_level = claude_native_mode_to_approval_level(&reported);
        s.native_mode = reported;
    }

    Ok(ClaudeProcess {
        child,
        lifetime,
        transport,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClaudeStopOutcome {
    Stopped,
    NeedsRestart,
}

/// Deterministically finish an interrupted Claude turn:
/// - If already idle, cancels any stale pending permissions and returns immediately.
/// - Otherwise sends `interrupt` without blocking on `control_response` and waits on `turn_notify`
///   up to `wait_timeout` for the aborted turn's `result`.
/// - When `require_idle` is false (`abort` / Play on a mid-turn queued message), observing the
///   active turn finish (`completed_turns` advancing) counts as stopped even if Claude immediately
///   started a queued follow-up turn within milliseconds, so we never kill the follow-up turn.
/// - If `result` does not arrive within `wait_timeout`, stops the wedged Claude process under a
///   fresh generation and returns `NeedsRestart` so the caller can ack `abort` immediately before
///   spawning the resumed process (or restart before writing a new `send(interrupt: true)` turn).
#[allow(clippy::too_many_arguments)]
fn stop_claude_turn_or_kill(
    proc: &mut ClaudeProcess,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
    wait_timeout: Duration,
    require_idle: bool,
) -> ClaudeStopOutcome {
    let (was_working, mut last_seen_turns) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.working {
            s.last_turn_interrupted = true;
            s.turn_interrupt_requested = true;
        }
        (s.working, s.completed_turns)
    };
    cancel_all_pending_claude(&proc.transport, state);
    if !was_working {
        return ClaudeStopOutcome::Stopped;
    }
    let deadline = Instant::now() + wait_timeout;
    // Re-check turn state after cancelling pending permissions so we never send a late
    // `interrupt` into a queued follow-up turn that started while we were cancelling permissions.
    let should_send_interrupt = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.child_exited {
            None
        } else if !s.working {
            return ClaudeStopOutcome::Stopped;
        } else if s.completed_turns != last_seen_turns {
            if !require_idle {
                return ClaudeStopOutcome::Stopped;
            }
            last_seen_turns = s.completed_turns;
            s.last_turn_interrupted = true;
            s.turn_interrupt_requested = true;
            Some(())
        } else {
            Some(())
        }
    };
    let send_ok = if should_send_interrupt.is_some() {
        match proc
            .transport
            .send_control_request_no_wait(json!({ "subtype": "interrupt" }))
        {
            Ok(()) => true,
            Err(err) => {
                eprintln!("[Claude Native] Warning: interrupt control_request write failed: {err}");
                false
            }
        }
    } else {
        false
    };
    if send_ok {
        let mut guard = state.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if guard.child_exited {
                break;
            }
            if !guard.working {
                return ClaudeStopOutcome::Stopped;
            }
            if guard.completed_turns != last_seen_turns {
                if !require_idle {
                    return ClaudeStopOutcome::Stopped;
                }
                last_seen_turns = guard.completed_turns;
                guard.last_turn_interrupted = true;
                guard.turn_interrupt_requested = true;
                drop(guard);
                cancel_all_pending_claude(&proc.transport, state);
                let still_live = {
                    let s = state.lock().unwrap_or_else(|p| p.into_inner());
                    if s.child_exited {
                        false
                    } else if !s.working {
                        return ClaudeStopOutcome::Stopped;
                    } else {
                        true
                    }
                };
                if !still_live {
                    break;
                }
                if let Err(err) = proc
                    .transport
                    .send_control_request_no_wait(json!({ "subtype": "interrupt" }))
                {
                    eprintln!(
                        "[Claude Native] Warning: follow-up interrupt control_request write failed: {err}"
                    );
                    break;
                }
                guard = state.lock().unwrap_or_else(|p| p.into_inner());
                continue;
            }
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline.saturating_duration_since(now);
            let (next_guard, _) = turn_notify
                .wait_timeout(guard, remaining)
                .unwrap_or_else(|p| p.into_inner());
            guard = next_guard;
        }
    }

    // The aborted turn's `result` did not arrive in time (or the child exited during interrupt):
    // clean up the old Claude process under a fresh generation so stale events/results can never
    // correlate with future turns.
    process_gen.fetch_add(1, Ordering::AcqRel);
    *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
    stop_claude_gracefully(
        &proc.transport,
        &mut proc.child,
        &mut proc.lifetime,
        child_pid,
    );
    {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.working = false;
        s.turn_interrupt_requested = false;
        s.safety_stop_taken_back = false;
        s.compacting = false;
        s.compacting_started_at = None;
        s.active_turn_user_msg = None;
        s.pending_auth_retry = None;
        s.last_error = None;
        s.last_auth_error = None;
        s.last_turn_stop_error = None;
        s.turn_saw_api_error = None;
        s.turn_saw_auth_error = None;
        s.child_pid = 0;
        s.pending_requests.clear();
        s.clear_live_turn_output();
    }
    ClaudeStopOutcome::NeedsRestart
}

#[allow(clippy::too_many_arguments)]
fn restart_claude_after_stop(
    proc: &mut ClaudeProcess,
    spec: &AcpAgentSpec,
    parsed: &HostArgs,
    cwd: &str,
    spool_session_id: &str,
    record_target: Option<&super::child_lifetime::ChildRecordTarget>,
    state: &Arc<Mutex<ClaudeState>>,
    turn_notify: &Arc<Condvar>,
    activity: &ClaudeActivityReporter,
    mode_sync_lock: &Arc<Mutex<()>>,
    child_pid: &Arc<AtomicU32>,
    active_transport: &Arc<Mutex<Option<Arc<ClaudeTransport>>>>,
    process_gen: &Arc<AtomicU64>,
) -> Result<(), String> {
    let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
    let (resume_id, model, effort, read_only, level) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.child_exited = false;
        (
            s.native_session_id.clone(),
            s.current_model.clone(),
            s.current_effort.clone(),
            s.read_only,
            s.explicit_approval_level.then_some(s.approval_level),
        )
    };
    let next_proc = match spawn_and_init_claude(
        spec,
        parsed,
        cwd,
        spool_session_id,
        record_target,
        resume_id.as_deref(),
        false,
        model.as_deref(),
        effort.as_deref(),
        read_only,
        level,
        state,
        turn_notify,
        activity,
        mode_sync_lock,
        child_pid,
        active_transport,
        process_gen,
        new_gen,
    ) {
        Ok(p) => p,
        Err(_err)
            if resume_id.as_deref().is_some_and(|id| {
                crate::agent_transcripts::find_claude_transcript(id).is_none()
            }) =>
        {
            // Only when NO transcript exists on disk for `resume_id` (turn-1 abort before Claude
            // ever persisted a conversation) retry once with a fresh session. Never wipe
            // `native_session_id` or open a blank chat when a persisted transcript exists.
            let retry_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.native_session_id = None;
                s.child_exited = false;
            }
            spawn_and_init_claude(
                spec,
                parsed,
                cwd,
                spool_session_id,
                record_target,
                None,
                false,
                model.as_deref(),
                effort.as_deref(),
                read_only,
                level,
                state,
                turn_notify,
                activity,
                mode_sync_lock,
                child_pid,
                active_transport,
                process_gen,
                retry_gen,
            )?
        }
        Err(err) => return Err(err),
    };
    *proc = next_proc;
    Ok(())
}

pub(super) fn run(spec: &AcpAgentSpec, parsed: HostArgs) -> i32 {
    let cwd_path = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let cwd = cwd_path.to_string_lossy().to_string();
    let writable_roots = canonicalize_writable_roots(&cwd_path, &parsed.writable_roots);
    let endpoint = GxserverEndpoint::from_env_or_secret_file(parsed.channel_secret_file.as_deref());
    if let Some(ep) = endpoint.as_ref() {
        super::live_rate_limits::install(ep);
        super::options_changed::install(ep, "claude");
    }
    let spool_session_id = endpoint
        .as_ref()
        .map(|ep| ep.session_id.clone())
        .unwrap_or_else(|| format!("local-{}", std::process::id()));

    println!("Ghostex Native Host · {} · Starting...", spec.display_name);
    let _ = std::io::stdout().flush();

    let gx_paths = crate::paths::get_gxserver_paths(None);
    let signal_guard = TerminationSignalGuard::install();

    let state = Arc::new(Mutex::new(ClaudeState::new(
        parsed.approval_level,
        parsed.read_only,
        cwd_path.clone(),
        writable_roots,
        parsed.model.clone(),
        parsed.effort.clone(),
    )));
    state.lock().unwrap_or_else(|p| p.into_inner()).gxserver = endpoint.clone();
    let turn_notify = Arc::new(Condvar::new());
    let mode_sync_lock = Arc::new(Mutex::new(()));
    if !parsed.fork_session {
        if let Some(resume_id) = parsed
            .resume_session_id
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            let resumed_size = transcript_path_for_session("claude", resume_id)
                .and_then(|transcript| super::claude_last_size::last_size(&transcript));
            let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
            state.native_session_id = Some(resume_id.to_string());
            state.resumed_size = resumed_size;
        }
    }
    let activity = ClaudeActivityReporter::start(endpoint.clone(), state.clone());
    let shutting_down = Arc::new(AtomicBool::new(false));
    let child_pid = Arc::new(AtomicU32::new(0));
    let active_transport: Arc<Mutex<Option<Arc<ClaudeTransport>>>> = Arc::new(Mutex::new(None));
    let process_gen = Arc::new(AtomicU64::new(1));

    let record_target = endpoint
        .as_ref()
        .map(super::child_lifetime::ChildRecordTarget::from_endpoint);
    let mut proc = match spawn_and_init_claude(
        spec,
        &parsed,
        &cwd,
        &spool_session_id,
        record_target.as_ref(),
        parsed.resume_session_id.as_deref(),
        parsed.fork_session,
        parsed.model.as_deref(),
        parsed.effort.as_deref(),
        parsed.read_only,
        parsed.approval_level,
        &state,
        &turn_notify,
        &activity,
        &mode_sync_lock,
        &child_pid,
        &active_transport,
        &process_gen,
        1,
    ) {
        Ok(p) => p,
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
    };

    #[cfg(unix)]
    {
        let pid_sig = child_pid.clone();
        let transport_sig = active_transport.clone();
        let down_sig = shutting_down.clone();
        let ep_sig = endpoint.clone();
        let target_sig = record_target.clone();
        let state_sig = state.clone();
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
                background::shut_down(&state_sig);
                if let Some(ep) = ep_sig.as_ref() {
                    ep.close_channel();
                }
                std::process::exit(143);
            }
        });
    }

    let native_sid = state
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .native_session_id
        .clone();
    println!(
        "Ghostex Native Host · {} · Ready (conversation: {})",
        spec.display_name,
        native_sid.as_deref().unwrap_or("pending")
    );
    let _ = std::io::stdout().flush();
    activity.sync();
    background::start_watcher(background::Watcher {
        spec: *spec,
        parsed: parsed.clone(),
        cwd: cwd.clone(),
        state: state.clone(),
        active_transport: active_transport.clone(),
        shutting_down: shutting_down.clone(),
    });

    // 3. Main `/api/agentChatChannel` long-poll loop.
    let mut switch_to_cli_requested = false;
    let capabilities = json!([
        "acp",
        "send",
        "mid_turn_send",
        "abort",
        "approve",
        "answer_question",
        "stage_question",
        "model",
        "mode",
        "state",
        "switch_to_cli",
        "rewind"
    ]);
    let channel_agent = format!("acp:{}", spec.family);
    let mut reconnecting = false;
    let mut crash_restarts: VecDeque<Instant> = VecDeque::new();

    loop {
        if shutting_down.load(Ordering::Acquire) {
            break;
        }
        let retry_msg = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            s.pending_auth_retry.take()
        };
        if let Some(mut retry_user_msg) = retry_msg {
            let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            stop_claude_gracefully(
                &proc.transport,
                &mut proc.child,
                &mut proc.lifetime,
                &child_pid,
            );
            let (resume_id, model, effort, read_only, level) = {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.child_pid = 0;
                s.child_exited = false;
                s.pending_requests.clear();
                s.clear_live_turn_output();
                (
                    s.native_session_id.clone(),
                    s.current_model.clone(),
                    s.current_effort.clone(),
                    s.read_only,
                    s.explicit_approval_level.then_some(s.approval_level),
                )
            };
            match spawn_and_init_claude(
                spec,
                &parsed,
                &cwd,
                &spool_session_id,
                record_target.as_ref(),
                resume_id.as_deref(),
                false,
                model.as_deref(),
                effort.as_deref(),
                read_only,
                level,
                &state,
                &turn_notify,
                &activity,
                &mode_sync_lock,
                &child_pid,
                &active_transport,
                &process_gen,
                new_gen,
            ) {
                Ok(next_proc) => {
                    proc = next_proc;
                    let sid = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .native_session_id
                        .clone();
                    if let Some(sid_str) = sid.as_deref() {
                        retry_user_msg["session_id"] = json!(sid_str);
                    }
                    if let Err(err) = proc.transport.write_json(&retry_user_msg) {
                        eprintln!(
                            "[Claude Native] Failed to replay turn after OAuth restart: {err}"
                        );
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.working = false;
                        s.turn_interrupt_requested = false;
                        s.last_auth_error = Some(format!(
                            "Failed to authenticate: OAuth session expired ({err})."
                        ));
                        s.last_turn_stop_error = Some("authentication_failed".to_string());
                        drop(s);
                        activity.sync();
                    } else {
                        println!("[Claude Native] Replayed turn after credential refresh restart.");
                        let _ = std::io::stdout().flush();
                    }
                }
                Err(err) => {
                    eprintln!("[Claude Native] Could not restart Claude after OAuth error: {err}");
                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                    s.working = false;
                    s.turn_interrupt_requested = false;
                    s.last_auth_error = Some(format!(
                        "Failed to authenticate: OAuth session expired ({err})."
                    ));
                    s.last_turn_stop_error = Some("authentication_failed".to_string());
                    drop(s);
                    activity.sync();
                }
            }
            continue;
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
                println!("\r\n[Claude Native] Agent process exited repeatedly; stopping host.");
                break;
            }
            crash_restarts.push_back(now);
            println!("\r\n[Claude Native] Agent process exited unexpectedly; restarting...");
            let _ = std::io::stdout().flush();
            thread::sleep(Duration::from_millis(500));
            let new_gen = process_gen.fetch_add(1, Ordering::AcqRel) + 1;
            *active_transport.lock().unwrap_or_else(|p| p.into_inner()) = None;
            stop_claude_gracefully(
                &proc.transport,
                &mut proc.child,
                &mut proc.lifetime,
                &child_pid,
            );
            let (resume_id, model, effort, read_only, level) = {
                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                s.working = false;
                s.turn_interrupt_requested = false;
                s.compacting = false;
                s.compacting_started_at = None;
                s.child_pid = 0;
                s.child_exited = false;
                s.pending_requests.clear();
                s.clear_live_turn_output();
                (
                    s.native_session_id.clone(),
                    s.current_model.clone(),
                    s.current_effort.clone(),
                    s.read_only,
                    s.explicit_approval_level.then_some(s.approval_level),
                )
            };
            match spawn_and_init_claude(
                spec,
                &parsed,
                &cwd,
                &spool_session_id,
                record_target.as_ref(),
                resume_id.as_deref(),
                false,
                model.as_deref(),
                effort.as_deref(),
                read_only,
                level,
                &state,
                &turn_notify,
                &activity,
                &mode_sync_lock,
                &child_pid,
                &active_transport,
                &process_gen,
                new_gen,
            ) {
                Ok(next_proc) => {
                    proc = next_proc;
                    println!(
                        "\r\n[Claude Native] Agent process restarted and conversation resumed."
                    );
                    let _ = std::io::stdout().flush();
                    activity.sync();
                    continue;
                }
                Err(err) => {
                    eprintln!("[Claude Native] Failed to restart crashed agent process: {err}");
                    break;
                }
            }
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
                    let (current, explicit) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.approval_level, s.explicit_approval_level)
                    };
                    if desired != current || !explicit {
                        let _ = apply_claude_approval_level(
                            &proc.transport,
                            &state,
                            &mode_sync_lock,
                            desired,
                            false,
                        );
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
            match kind {
                "state" => {
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
                    ep.ack(id, true, snap, None);
                }
                "abort" => {
                    let outcome = stop_claude_turn_or_kill(
                        &mut proc,
                        &state,
                        &turn_notify,
                        &child_pid,
                        &active_transport,
                        &process_gen,
                        Duration::from_secs(4),
                        false,
                    );
                    activity.sync();
                    ep.ack(id, true, json!({ "aborted": true }), None);
                    if outcome == ClaudeStopOutcome::NeedsRestart {
                        ep.defer_batched_commands_on_restart(cmd_iter.by_ref());
                        if let Err(err) = restart_claude_after_stop(
                            &mut proc,
                            spec,
                            &parsed,
                            &cwd,
                            &spool_session_id,
                            record_target.as_ref(),
                            &state,
                            &turn_notify,
                            &activity,
                            &mode_sync_lock,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                        ) {
                            eprintln!(
                                "[Claude Native] Warning: could not restart Claude after stop: {err}"
                            );
                            state.lock().unwrap_or_else(|p| p.into_inner()).child_exited = true;
                            activity.sync();
                        } else {
                            activity.sync();
                        }
                        break;
                    }
                }
                "approve" => {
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
                                    !p.is_question && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| !p.is_question)
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("No pending Claude approval."));
                        continue;
                    };
                    let norm = decision.trim().to_ascii_lowercase();
                    let is_deny = matches!(
                        norm.as_str(),
                        "deny"
                            | "reject"
                            | "reject_once"
                            | "reject_always"
                            | "escape"
                            | "cancel"
                            | "\x1b"
                            | "n"
                            | "no"
                    );
                    let leaving_plan = !is_deny && req.tool_name == "ExitPlanMode";
                    let res = if is_deny {
                        proc.transport.control_respond_deny(
                            &req.request_id,
                            "User denied permission.",
                            false,
                            req.tool_use_id.as_deref(),
                        )
                    } else {
                        proc.transport.control_respond_allow(
                            &req.request_id,
                            req.raw_input,
                            req.tool_use_id.as_deref(),
                        )
                    };
                    match res {
                        Ok(()) => {
                            if leaving_plan {
                                let level = {
                                    let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                    s.read_only = false;
                                    s.approval_level
                                };
                                let _ = apply_claude_approval_level(
                                    &proc.transport,
                                    &state,
                                    &mode_sync_lock,
                                    level,
                                    true,
                                );
                            }
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "answer_question" => {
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
                                    p.is_question && p.tool_use_id.as_deref() == Some(wanted)
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        } else {
                            s.pending_requests
                                .iter()
                                .position(|p| {
                                    // Which model goes on is answered by name only.
                                    p.is_question
                                        && !model_switch_question::is_model_switch_id(
                                            p.tool_use_id.as_deref(),
                                        )
                                })
                                .and_then(|idx| s.pending_requests.remove(idx))
                        }
                    };
                    let Some(req) = req else {
                        ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION"));
                        continue;
                    };
                    let res =
                        if model_switch_question::is_model_switch_id(req.tool_use_id.as_deref()) {
                            let picked = model_switch_question::picked(&req.raw_input, &selections);
                            if picked == model_switch_question::cancelled() {
                                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                s.safety_stop_taken_back = s.working;
                            }
                            proc.transport
                                .control_respond_dialog(&req.request_id, picked)
                        } else if let Some(updated_input) =
                            build_ask_user_answers(&req.raw_input, &selections)
                        {
                            proc.transport.control_respond_allow(
                                &req.request_id,
                                updated_input,
                                req.tool_use_id.as_deref(),
                            )
                        } else {
                            proc.transport.control_respond_deny(
                                &req.request_id,
                                "User dismissed the question.",
                                false,
                                req.tool_use_id.as_deref(),
                            )
                        };
                    match res {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(id, true, json!({ "answered": true }), None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                // The safety check card's next stage (model_switch_question/handover.rs).
                "stage_question" => {
                    let wanted = params.get("toolUseId").and_then(Value::as_str);
                    let stage = params
                        .get("stage")
                        .and_then(Value::as_str)
                        .and_then(model_switch_question::Stage::from_name);
                    match (wanted, stage) {
                        (Some(card), Some(stage)) if stage_question(&state, card, stage) => {
                            if stage == model_switch_question::Stage::Writing {
                                give_up_writing_later(&state, &activity, card);
                            }
                            activity.sync();
                            ep.ack(id, true, json!({ "staged": true }), None);
                        }
                        _ => ep.ack(id, false, Value::Null, Some("NO_PENDING_QUESTION")),
                    }
                }
                "model" => {
                    let model = params
                        .get("model")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let effort = params
                        .get("effort")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if !model.is_empty() {
                        let answer = match proc.transport.control_request(
                            json!({ "subtype": "set_model", "model": model }),
                            CLAUDE_CTRL_TIMEOUT,
                        ) {
                            Ok(answer) => answer,
                            Err(err) => {
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        };
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .current_model = Some(model_switch::picked_model(&model, &answer));
                        super::options_changed::notify();
                    }
                    if !effort.is_empty() {
                        // Claude Code 2.1.284+ keeps Ultracode as a switch beside the effort
                        // level (Ultracode runs at xhigh). In Ghostex it is the level after Max,
                        // so every live change sets both: picking High after Ultracode must turn
                        // the switch off, or the session keeps running dynamic workflows at about
                        // 3.5 times the cost (GitHub #694, same as the launch path in
                        // agents/claude_launch_ultracode.rs).
                        let flag_settings = if effort.eq_ignore_ascii_case("ultracode") {
                            json!({ "effortLevel": "xhigh", "ultracode": true })
                        } else {
                            json!({ "effortLevel": effort, "ultracode": false })
                        };
                        if let Err(err) = proc.transport.control_request(
                            json!({
                                "subtype": "apply_flag_settings",
                                "settings": flag_settings,
                            }),
                            CLAUDE_CTRL_TIMEOUT,
                        ) {
                            ep.ack(
                                id,
                                false,
                                Value::Null,
                                Some(&format!("Could not update Claude effort level: {err}")),
                            );
                            continue;
                        }
                        state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .current_effort = Some(effort);
                    }
                    let snap = state
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .snapshot_json();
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
                    if let Err(err) = apply_claude_approval_level(
                        &proc.transport,
                        &state,
                        &mode_sync_lock,
                        level,
                        level != AcpApprovalLevel::Ask,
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
                    let (is_working, has_pending) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        (s.working, !s.pending_requests.is_empty())
                    };
                    if !interrupt && has_pending {
                        ep.ack(id, false, Value::Null, Some("ACP_AGENT_WAITING_INPUT"));
                        continue;
                    }
                    let content = match build_claude_user_content(&gx_paths, &text, &images) {
                        Ok(c) => c,
                        Err(err) => {
                            ep.ack(id, false, Value::Null, Some(&err));
                            continue;
                        }
                    };
                    if !is_working {
                        match background::apply_before_send(
                            &mut proc,
                            spec,
                            &parsed,
                            &cwd,
                            &spool_session_id,
                            record_target.as_ref(),
                            &state,
                            &turn_notify,
                            &activity,
                            &mode_sync_lock,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            &text,
                            !images.is_empty(),
                        ) {
                            background::Applied::Compacted => {
                                let snap = state
                                    .lock()
                                    .unwrap_or_else(|p| p.into_inner())
                                    .snapshot_json();
                                ep.ack(
                                    id,
                                    true,
                                    json!({
                                        "accepted": true,
                                        "compacted": true,
                                        "sessionId": snap["nativeSessionId"],
                                        "transcriptPath": snap["transcriptPath"],
                                        "childPid": snap["childPid"],
                                    }),
                                    None,
                                );
                                continue;
                            }
                            background::Applied::Switched | background::Applied::No => {}
                        }
                    }
                    if is_working && !interrupt {
                        let sid = state
                            .lock()
                            .unwrap_or_else(|p| p.into_inner())
                            .native_session_id
                            .clone();
                        let mut user_msg = json!({
                            "type": "user",
                            "message": {
                                "role": "user",
                                "content": content,
                            }
                        });
                        if let Some(sid_str) = sid.as_deref() {
                            user_msg["session_id"] = json!(sid_str);
                        }
                        println!("\r\n[Claude Native] Queued mid-turn message...");
                        let _ = std::io::stdout().flush();
                        match proc.transport.write_json(&user_msg) {
                            Ok(()) => {
                                ep.ack(
                                    id,
                                    true,
                                    json!({
                                        "accepted": true,
                                        "midTurn": true,
                                        "sessionId": sid,
                                    }),
                                    None,
                                );
                            }
                            Err(err) => {
                                ep.ack(id, false, Value::Null, Some(&err));
                            }
                        }
                        continue;
                    }
                    if is_working && interrupt {
                        let outcome = stop_claude_turn_or_kill(
                            &mut proc,
                            &state,
                            &turn_notify,
                            &child_pid,
                            &active_transport,
                            &process_gen,
                            Duration::from_secs(4),
                            true,
                        );
                        if outcome == ClaudeStopOutcome::NeedsRestart {
                            if let Err(err) = restart_claude_after_stop(
                                &mut proc,
                                spec,
                                &parsed,
                                &cwd,
                                &spool_session_id,
                                record_target.as_ref(),
                                &state,
                                &turn_notify,
                                &activity,
                                &mode_sync_lock,
                                &child_pid,
                                &active_transport,
                                &process_gen,
                            ) {
                                state.lock().unwrap_or_else(|p| p.into_inner()).child_exited = true;
                                activity.sync();
                                ep.ack(id, false, Value::Null, Some(&err));
                                continue;
                            }
                        }
                    }
                    cancel_all_pending_claude(&proc.transport, &state);
                    let sid = {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.working = true;
                        s.turn_is_command = text.trim_start().starts_with('/');
                        s.turn_ran_no_model = false;
                        s.compacting = false;
                        s.compacting_started_at = None;
                        s.last_turn_interrupted = false;
                        s.turn_interrupt_requested = false;
                        s.last_turn_stop_error = None;
                        s.last_auth_error = None;
                        s.last_error = None;
                        s.active_turn_auth_retried = false;
                        s.turn_saw_auth_error = None;
                        s.turn_saw_api_error = None;
                        s.pending_auth_retry = None;
                        s.clear_live_turn_output();
                        s.native_session_id.clone()
                    };
                    let mut user_msg = json!({
                        "type": "user",
                        "message": {
                            "role": "user",
                            "content": content,
                        }
                    });
                    if let Some(sid_str) = sid.as_deref() {
                        user_msg["session_id"] = json!(sid_str);
                    }
                    {
                        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                        s.active_turn_user_msg = Some(user_msg.clone());
                    }
                    // The user's rules can change between turns (a settings file edited).
                    refresh_claude_ask_rules(&proc.transport, &state);
                    activity.sync();
                    println!("\r\n[Claude Native] Turn started...");
                    let _ = std::io::stdout().flush();
                    match proc.transport.write_json(&user_msg) {
                        Ok(()) => {
                            activity.sync();
                            ep.ack(
                                id,
                                true,
                                json!({ "accepted": true, "sessionId": sid }),
                                None,
                            );
                        }
                        Err(err) => {
                            {
                                let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                                s.working = false;
                                s.last_turn_interrupted = true;
                                s.turn_interrupt_requested = false;
                            }
                            activity.sync();
                            ep.ack(id, false, Value::Null, Some(&err));
                        }
                    }
                }
                "rewind" => {
                    let leaf_id = params
                        .get("leafId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|leaf| !leaf.is_empty())
                        .map(str::to_string);
                    match rewind::rewind_claude(
                        &mut proc,
                        spec,
                        &parsed,
                        &cwd,
                        &spool_session_id,
                        record_target.as_ref(),
                        &state,
                        &turn_notify,
                        &activity,
                        &mode_sync_lock,
                        &child_pid,
                        &active_transport,
                        &process_gen,
                        leaf_id,
                    ) {
                        Ok(result) => {
                            activity.sync();
                            ep.ack(id, true, result, None);
                        }
                        Err(err) => ep.ack(id, false, Value::Null, Some(&err)),
                    }
                }
                "switch_to_cli" => {
                    let interrupt = params
                        .get("interrupt")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let (is_working, has_pending, sid, carry_model, carry_effort) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        let model = s.current_model.as_deref().map(|m| {
                            crate::agent_model_catalog::preserve_claude_1m_context(
                                Some(m),
                                m,
                                s.usage_window_size,
                            )
                        });
                        (
                            s.working,
                            !s.pending_requests.is_empty(),
                            s.native_session_id.clone(),
                            model,
                            s.current_effort.clone(),
                        )
                    };
                    if (is_working || has_pending) && !interrupt {
                        ep.ack(
                            id,
                            false,
                            Value::Null,
                            Some("Claude is working on a turn. Wait or interrupt before switching to Terminal."),
                        );
                        continue;
                    }
                    cancel_all_pending_claude(&proc.transport, &state);
                    if is_working {
                        {
                            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
                            if s.working {
                                s.last_turn_interrupted = true;
                                s.turn_interrupt_requested = true;
                            }
                        }
                        let _ = proc.transport.control_request(
                            json!({ "subtype": "interrupt" }),
                            Duration::from_secs(3),
                        );
                    }
                    shutting_down.store(true, Ordering::Release);
                    process_gen.fetch_add(1, Ordering::AcqRel);
                    stop_claude_gracefully(
                        &proc.transport,
                        &mut proc.child,
                        &mut proc.lifetime,
                        &child_pid,
                    );
                    ep.ack(
                        id,
                        true,
                        json!({
                            "switched": true,
                            "nativeSessionId": sid,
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
                        Some(&format!("Unsupported Claude Native command: {other}")),
                    );
                }
            }
        }
    }

    background::shut_down(&state);
    if switch_to_cli_requested {
        drop(signal_guard);
        let (sid, approval_level, read_only, carry_model, carry_effort) = {
            let s = state.lock().unwrap_or_else(|p| p.into_inner());
            let model = s.current_model.as_deref().map(|m| {
                crate::agent_model_catalog::preserve_claude_1m_context(
                    Some(m),
                    m,
                    s.usage_window_size,
                )
            });
            (
                s.native_session_id.clone(),
                s.approval_level,
                s.read_only,
                model,
                s.current_effort.clone(),
            )
        };
        return exec_interactive_cli(
            spec,
            parsed.cli_command.as_deref(),
            sid.as_deref(),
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
    stop_claude_gracefully(
        &proc.transport,
        &mut proc.child,
        &mut proc.lifetime,
        &child_pid,
    );
    if let Some(ep) = endpoint.as_ref() {
        ep.close_channel();
    }
    drop(signal_guard);
    0
}
