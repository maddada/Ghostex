//! What the host knows about the running Claude chat, and the activity it reports.

use super::*;

pub(super) struct ClaudeState {
    pub(super) native_session_id: Option<String>,
    pub(super) working: bool,
    pub(super) completed_turns: u64,
    pub(super) last_turn_interrupted: bool,
    pub(super) turn_interrupt_requested: bool,
    /// The user took back what a safety check stopped, so the error Claude ends that turn with is
    /// no news (model_switch_question.rs).
    pub(super) safety_stop_taken_back: bool,
    pub(super) last_turn_stop_error: Option<String>,
    /// The turn in flight was started by a message that begins with `/`.
    pub(super) turn_is_command: bool,
    /// That command's turn ended without a model reply (CDXC:Notifications 2026-12-05 in
    /// agents/command_turns.rs).
    pub(super) turn_ran_no_model: bool,
    pub(super) last_auth_error: Option<String>,
    pub(super) last_error: Option<(Option<String>, String)>,
    pub(super) compacting: bool,
    pub(super) compacting_started_at: Option<String>,
    pub(super) active_turn_user_msg: Option<Value>,
    pub(super) active_turn_auth_retried: bool,
    pub(super) turn_saw_auth_error: Option<String>,
    pub(super) turn_saw_api_error: Option<(Option<String>, String)>,
    pub(super) pending_auth_retry: Option<Value>,
    pub(super) approval_level: AcpApprovalLevel,
    pub(super) explicit_approval_level: bool,
    pub(super) read_only: bool,
    pub(super) native_mode: String,
    pub(super) cwd: PathBuf,
    pub(super) writable_roots: Vec<PathBuf>,
    pub(super) current_model: Option<String>,
    pub(super) current_effort: Option<String>,
    pub(super) available_models: Value,
    pub(super) pending_requests: VecDeque<PendingClaudeRequest>,
    /// The last thing an MCP server asked that the card couldn't show, until it is closed.
    pub(super) declined_elicitation: Option<elicitation::DeclinedElicitation>,
    /// How often a safety check stopped this chat (model_switch_question.rs).
    pub(super) safety_stops: u32,
    pub(super) live_stream_text: String,
    pub(super) live_stream_started_at: Option<String>,
    pub(super) live_thought_text: String,
    pub(super) live_thought_started_at: Option<String>,
    pub(super) live_tool_label: Option<String>,
    pub(super) live_tool_detail: Option<String>,
    pub(super) live_tool_started_at: Option<String>,
    pub(super) usage_used_tokens: Option<u64>,
    /// A resumed chat's size at its last reply, shown until Claude reports one (claude_last_size.rs).
    /// It decides nothing in here: it is what the chat had, not a reading of this process.
    pub(super) resumed_size: Option<u64>,
    pub(super) usage_window_size: Option<u64>,
    pub(super) last_event_at_ms: i64,
    pub(super) child_pid: u32,
    pub(super) child_exited: bool,
    /// This chat's own channel to gxserver, for asking what its coordinator handed it to read.
    pub(super) gxserver: Option<GxserverEndpoint>,
    /// The Claude ask rules for shell commands in force (`refresh_claude_ask_rules`); `None`
    /// until Claude says, and when it does not.
    pub(super) shell_ask_rules: Option<Vec<String>>,
    /// Claude left `get_settings` unanswered until its time ran out.
    pub(super) ask_rules_unanswered: bool,
    /// Row a rewind resumed Claude at, kept for every restart until the next turn finishes.
    pub(super) resume_session_at: Option<String>,
    /// Id of the empty conversation a rewind to the first prompt started, until its first turn.
    pub(super) fresh_session_id: Option<String>,
    /// Claude's guess at the user's next message after the last turn (`prompt_suggestion`), until
    /// the next turn starts (see [`PROMPT_SUGGESTION_ENV`]).
    pub(super) prompt_suggestion: Option<String>,
    /// The summary prepared beside the chat (driver_claude_background_compaction.rs).
    pub(super) background: background::BackgroundCompaction,
    /// Messages Claude was given and has not recorded yet (unrecorded.rs).
    pub(super) unrecorded: unrecorded::UnrecordedMessages,
}

impl ClaudeState {
    pub(super) fn new(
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
            declined_elicitation: None,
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
            unrecorded: Default::default(),
        }
    }

    pub(super) fn clear_live_turn_output(&mut self) {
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
                "label": self.background.compacting_label(),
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

    pub(super) fn snapshot_json(&self) -> Value {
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
            "notices": elicitation::DeclinedElicitation::to_json(self.declined_elicitation.as_ref()),
            "liveActivity": self.live_activity_json(),
            "contextUsage": self.context_usage_json(),
            "promptSuggestion": self.prompt_suggestion,
            "lastEventAtMs": self.last_event_at_ms,
            "transcriptPath": transcript_path,
            "childPid": self.child_pid,
            "childExited": self.child_exited,
            "unrecordedMessages": self.unrecorded.count(),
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
pub(super) fn stage_question(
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
pub(super) fn give_up_writing_later(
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
pub(super) struct ClaudeActivityReporter {
    pub(super) tx: Option<mpsc::Sender<()>>,
}

impl ClaudeActivityReporter {
    pub(super) fn start(
        endpoint: Option<GxserverEndpoint>,
        state: Arc<Mutex<ClaudeState>>,
    ) -> Self {
        let Some(ep) = endpoint else {
            return Self { tx: None };
        };
        let (tx, rx) = mpsc::channel::<()>();
        thread::spawn(move || {
            super::activity_report::deliver_reports(
                &rx,
                &super::activity_report::RETRY_DELAYS,
                super::activity_report::newest,
                |()| {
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
                    ep.report_activity_with_error(
                        "claude",
                        act,
                        sid.as_deref(),
                        None,
                        perm.as_ref(),
                        interrupted,
                        stop_error.as_deref(),
                    )
                },
            );
        });
        Self { tx: Some(tx) }
    }

    pub(super) fn sync(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(());
        }
    }
}

pub(super) struct ClaudeExitGuard {
    pub(super) state: Arc<Mutex<ClaudeState>>,
    pub(super) turn_notify: Arc<Condvar>,
    pub(super) process_gen: Arc<AtomicU64>,
    pub(super) my_gen: u64,
}
impl Drop for ClaudeExitGuard {
    fn drop(&mut self) {
        if self.process_gen.load(Ordering::Acquire) != self.my_gen {
            return;
        }
        {
            let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
            crate::acp::out_of_memory::agent_output_ended(s.working);
            s.child_exited = true;
            s.working = false;
            s.turn_interrupt_requested = false;
        }
        self.turn_notify.notify_all();
    }
}
