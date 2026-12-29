//! What the host knows about the running Codex chat, and the activity it reports.

use super::*;

const TURN_ID_HISTORY_CAP: usize = 64;

/// How long Codex may keep retrying one turn (`error { willRetry: true }` with no progress in
/// between) before Ghostex ends the turn with the last retry's error.
pub(super) const CODEX_RETRY_BUDGET: Duration = Duration::from_secs(10 * 60);

pub(super) fn codex_model_is_available(available_models: &Value, requested: &str) -> bool {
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

pub(super) fn push_capped_turn_id(ring: &mut VecDeque<String>, tid: String) {
    if ring.iter().any(|existing| existing == &tid) {
        return;
    }
    while ring.len() >= TURN_ID_HISTORY_CAP {
        ring.pop_front();
    }
    ring.push_back(tid);
}

pub(super) fn remove_turn_id(ring: &mut VecDeque<String>, tid: &str) -> bool {
    if let Some(pos) = ring.iter().position(|existing| existing == tid) {
        ring.remove(pos);
        true
    } else {
        false
    }
}

pub(super) struct CodexState {
    pub(super) thread_id: Option<String>,
    // Only thread/start in this host, before any turn was attempted, can safely
    // start over when changing permission profiles. Missing history is not a draft.
    pub(super) unprompted: bool,
    pub(super) thread_path: Option<String>,
    pub(super) active_turn_id: Option<String>,
    pub(super) awaiting_turn_start: bool,
    pub(super) ignored_turn_ids: VecDeque<String>,
    pub(super) completed_turn_ids: VecDeque<String>,
    pub(super) working: bool,
    pub(super) last_turn_interrupted: bool,
    pub(super) last_turn_stop_error: Option<String>,
    pub(super) last_error: Option<(Option<String>, String)>,
    pub(super) compacting: bool,
    pub(super) compacting_started_at: Option<String>,
    /// When Codex began its current run of `error { willRetry: true }` notices (reconnects,
    /// overloaded or 5xx retries), and the last such message. Cleared by any sign of progress.
    pub(super) retry_started_at: Option<Instant>,
    pub(super) retry_message: Option<String>,
    pub(super) recovery: Option<recovery::Recovery>,
    pub(super) approval_level: AcpApprovalLevel,
    pub(super) use_cli_default: bool,
    pub(super) read_only: bool,
    pub(super) deny_mode: CodexDenyMode,
    pub(super) active_profile: Option<&'static str>,
    /// True when a mid-turn upgrade needs a different Ghostex deny profile; applied deterministically
    /// at the next turn boundary (by restarting `app-server` and resuming the thread).
    pub(super) pending_profile_reload: bool,
    /// The profile of the user's own (by name) a chat may not run on, and the sentence the card's
    /// Details show: a thread opened on it showed a writable folder that cannot be kept in place
    /// (`keep_default::keep_reply_roots`), or Codex ran no command on it and still opened a thread
    /// that can write. The chat starts read-only while Codex's config names that profile.
    pub(super) keep_blocked: Option<(String, String)>,
    /// Non-empty when restarting/resuming `app-server` under the new approval profile failed
    /// (fail-closed: refuses new turns and surfaces a visible error notice instead of running looser).
    pub(super) fatal_error: Option<String>,
    pub(super) developer_instructions: Option<String>,
    pub(super) cwd: PathBuf,
    pub(super) writable_roots: Vec<PathBuf>,
    pub(super) current_model: Option<String>,
    pub(super) current_effort: Option<String>,
    /// Fast mode and Plan mode, sent with every turn.
    pub(super) turn_options: turn_options::CodexTurnOptions,
    /// What Codex reported beside its replies, shown as the chat's notice card.
    pub(super) notices: notices::CodexNotices,
    pub(super) available_models: Value,
    pub(super) pending_requests: VecDeque<PendingCodexRequest>,
    pub(super) file_change_items: HashMap<String, Value>,
    pub(super) live_stream_text: String,
    pub(super) live_stream_started_at: Option<String>,
    pub(super) live_thought_text: String,
    pub(super) live_thought_started_at: Option<String>,
    pub(super) live_tool_label: Option<String>,
    pub(super) live_tool_detail: Option<String>,
    pub(super) live_tool_started_at: Option<String>,
    pub(super) usage_used_tokens: Option<u64>,
    pub(super) usage_window_size: Option<u64>,
    pub(super) session_title: Option<String>,
    pub(super) last_event_at_ms: i64,
    pub(super) child_pid: u32,
    /// The shared Codex this chat runs in; `child_pid` is 0 then, because nothing may stop or
    /// measure the shared program as this chat's own.
    pub(super) shared_agent: Option<Value>,
    /// The shared Codex ended while it worked on this chat.
    pub(super) cut_off: bool,
    /// Why the shared Codex is ended on purpose, once it said so (`codex_share::EndReason`).
    pub(super) goodbye: Option<String>,
    pub(super) child_exited: bool,
}

impl CodexState {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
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
            shared_agent: None,
            cut_off: false,
            goodbye: None,
            child_exited: false,
        }
    }

    pub(super) fn clear_live_turn_output(&mut self) {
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

    /// Says that the reply Codex was working on is not complete.
    ///
    /// The message is never sent again: Codex may have acted on it already.
    pub(super) fn tell_cut_off(&mut self) {
        let why = match self.goodbye.as_deref() {
            Some("memory" | super::codex_share::ENDED_BY_KERNEL) => CUT_OFF_FOR_MEMORY_MESSAGE,
            _ => CUT_OFF_MESSAGE,
        };
        self.last_turn_stop_error = Some("error".to_string());
        self.last_error = Some((None, why.to_string()));
    }

    /// This chat has no Codex right now.
    pub(super) fn no_agent(&mut self) {
        self.child_pid = 0;
        self.shared_agent = None;
    }

    pub(super) fn snapshot_json(&self) -> Value {
        let transcript_path = self.thread_path.clone().or_else(|| {
            // A deferred host has no new path to publish. Keep the server's saved
            // profile path instead of replacing it with a global ID search.
            if self.child_pid == 0 && self.shared_agent.is_none() {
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
            "sharedAgent": self.shared_agent,
            "childExited": self.child_exited,
            "fatalError": self.fatal_error,
            "lastError": last_error,
            "authError": auth_error,
        })
    }
}

/// What a chat says when Codex stopped while it worked there.
const CUT_OFF_MESSAGE: &str = "Codex stopped unexpectedly while it was working, so this reply is not complete. Codex is running again: send a message to go on.";
const CUT_OFF_FOR_MEMORY_MESSAGE: &str = "Ghostex started Codex again because this computer was running out of memory, so this reply is not complete.";

#[derive(Clone)]
pub(super) struct CodexActivityReporter {
    pub(super) tx: Option<mpsc::Sender<()>>,
}

impl CodexActivityReporter {
    pub(super) fn start(endpoint: Option<GxserverEndpoint>, state: Arc<Mutex<CodexState>>) -> Self {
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
                        // Do not publish an unprompted fresh thread's id before the first turn:
                        // Codex writes no rollout yet and may replace this thread on an early
                        // approval/profile reload (`restart_codex_process`). `recovery::start`
                        // clears `unprompted` right before syncing on the first turn.
                        let publish_identity = !s.unprompted;
                        (
                            act,
                            publish_identity.then(|| s.thread_id.clone()).flatten(),
                            publish_identity.then(|| s.thread_path.clone()).flatten(),
                            front,
                            s.last_turn_interrupted,
                            s.last_turn_stop_error.clone(),
                        )
                    };
                    ep.report_activity_with_error(
                        "codex",
                        act,
                        sid.as_deref(),
                        path.as_deref(),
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

pub(super) struct CodexExitGuard {
    pub(super) state: Arc<Mutex<CodexState>>,
    pub(super) process_gen: Arc<AtomicU64>,
    pub(super) my_gen: u64,
}
impl Drop for CodexExitGuard {
    fn drop(&mut self) {
        if self.process_gen.load(Ordering::Acquire) != self.my_gen {
            return;
        }
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        crate::acp::out_of_memory::agent_output_ended(s.working);
        s.child_exited = true;
        s.cut_off = s.working && s.shared_agent.is_some();
        s.working = false;
    }
}
