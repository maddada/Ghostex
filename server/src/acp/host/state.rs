//! What the host knows about the running chat, and the activity it reports.

use super::*;

pub(super) struct HostState {
    pub(super) family: String,
    pub(super) native_session_id: Option<String>,
    pub(super) working: bool,
    pub(super) last_turn_interrupted: bool,
    pub(super) turn_generation: u64,
    pub(super) approval_level: AcpApprovalLevel,
    pub(super) read_only: bool,
    pub(super) in_flight_target_level: Option<AcpApprovalLevel>,
    pub(super) default_native_mode: Option<String>,
    pub(super) native_auto_active: bool,
    pub(super) cwd: PathBuf,
    pub(super) writable_roots: Vec<PathBuf>,
    pub(super) current_model: Option<String>,
    pub(super) current_effort: Option<String>,
    pub(super) current_mode: Option<String>,
    pub(super) available_models: Value,
    pub(super) available_modes: Value,
    pub(super) config_options: Value,
    pub(super) pending_permissions: VecDeque<HostPendingPermission>,
    pub(super) live_stream_text: String,
    pub(super) live_stream_started_at: Option<String>,
    /// Every text delta of the turn, for the slash-command reply Hermes and OMP record; the live
    /// message is only the current segment (`end_live_segment!`).
    pub(super) turn_reply_text: String,
    pub(super) live_thought_text: String,
    pub(super) live_thought_started_at: Option<String>,
    pub(super) live_tool_label: Option<String>,
    pub(super) live_tool_detail: Option<String>,
    pub(super) live_tool_started_at: Option<String>,
    pub(super) usage_used_tokens: Option<u64>,
    pub(super) usage_window_size: Option<u64>,
    pub(super) session_title: Option<String>,
    pub(super) last_event_at_ms: i64,
    /// When the current turn's prompt went to the agent (`turn_quiet.rs` counts quiet from here).
    pub(super) turn_started_at_ms: i64,
    pub(super) child_exited: bool,
    /// The process this chat shares with others, when it does (acp/agy_share/).
    pub(super) shared_agent: Value,
    pub(super) stopped_for_permissions: Option<String>,
    /// Why the last turn failed when the agent said it isn't signed in (the chat's sign-in card,
    /// session_chat_agent_sign_in.rs); cleared when the next turn starts.
    pub(super) last_auth_error: Option<String>,
}

impl HostState {
    pub(super) fn new(
        family: &str,
        approval_level: AcpApprovalLevel,
        read_only: bool,
        cwd: PathBuf,
        writable_roots: Vec<PathBuf>,
    ) -> Self {
        Self {
            family: family.to_string(),
            native_session_id: None,
            working: false,
            last_turn_interrupted: false,
            turn_generation: 0,
            approval_level,
            read_only,
            in_flight_target_level: None,
            default_native_mode: None,
            native_auto_active: false,
            cwd,
            writable_roots,
            current_model: None,
            current_effort: None,
            current_mode: None,
            available_models: Value::Array(Vec::new()),
            available_modes: Value::Array(Vec::new()),
            config_options: Value::Array(Vec::new()),
            pending_permissions: VecDeque::new(),
            live_stream_text: String::new(),
            live_stream_started_at: None,
            turn_reply_text: String::new(),
            live_thought_text: String::new(),
            live_thought_started_at: None,
            live_tool_label: None,
            live_tool_detail: None,
            live_tool_started_at: None,
            usage_used_tokens: None,
            usage_window_size: None,
            session_title: None,
            last_event_at_ms: now_ms(),
            turn_started_at_ms: now_ms(),
            child_exited: false,
            shared_agent: Value::Null,
            stopped_for_permissions: None,
            last_auth_error: None,
        }
    }

    pub(super) fn clear_live_turn_output(&mut self) {
        self.live_stream_text.clear();
        self.live_stream_started_at = None;
        self.turn_reply_text.clear();
        self.live_thought_text.clear();
        self.live_thought_started_at = None;
        self.live_tool_label = None;
        self.live_tool_detail = None;
        self.live_tool_started_at = None;
    }

    fn live_activity_json(&self) -> Value {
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
        let mut obj = serde_json::Map::new();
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

    pub(super) fn snapshot_json(&self) -> Value {
        let transcript_path = self
            .native_session_id
            .as_deref()
            .and_then(|id| transcript_path_for_session(&self.family, id))
            .map(|p| p.to_string_lossy().to_string());
        let model_catalog = if super::family_options::uses_config_option_catalog(&self.family) {
            super::family_options::model_catalog_json(
                &self.family,
                spec_for_family(&self.family)
                    .map(|spec| spec.display_name)
                    .unwrap_or(self.family.as_str()),
                &self.available_models,
                &self.config_options,
                self.current_model.as_deref(),
            )
        } else {
            None
        };
        json!({
            "family": self.family,
            "modelCatalog": model_catalog,
            "nativeSessionId": self.native_session_id,
            "working": self.working,
            "model": self.current_model,
            "effort": self.current_effort,
            "mode": self.approval_level.as_str(),
            "modeLabel": self.approval_level.label(),
            "approvalLevel": self.approval_level.as_str(),
            "nativeMode": self.current_mode,
            "nativeAutoActive": self.native_auto_active,
            "nativeAutoAvailable": find_advertised_auto_mode_id(&self.available_modes).is_some(),
            "availableModels": self.available_models,
            "availableModes": self.available_modes,
            "configOptions": self.config_options,
            "pendingPermission": self.pending_permissions.front().map(|p| p.perm.to_ghostex_prompt()),
            "pendingPermissionCount": self.pending_permissions.len(),
            "liveActivity": self.live_activity_json(),
            "contextUsage": self.context_usage_json(),
            "sessionTitle": self.session_title,
            "lastEventAtMs": self.last_event_at_ms,
            "transcriptPath": transcript_path,
            "childExited": self.child_exited,
            "sharedAgent": self.shared_agent,
            "notices": self.stopped_for_permissions.iter().map(|at| json!({
                "title": "Antigravity stopped replying",
                "detail": "Permissions changed during this reply. Send another message to continue.",
                "detectedAt": at,
            })).collect::<Vec<_>>(),
            "authError": self.last_auth_error,
        })
    }
}

/// Single ordered background worker for `/api/ingestAgentHookEvent` activity updates.
/// Every state transition sends a non-blocking wake signal; the worker reads the current
/// authoritative `pending_permissions.front()` / `working` / `idle` state before posting so a
/// stale `"working"` report can never overwrite a newly arrived `"attention"` card and the stdout
/// JSON-RPC reader never blocks on HTTP.
#[derive(Clone)]
pub(super) struct ActivityReporter {
    pub(super) tx: Option<mpsc::Sender<()>>,
}

impl ActivityReporter {
    pub(super) fn start(
        endpoint: Option<GxserverEndpoint>,
        state: Arc<Mutex<HostState>>,
        family: String,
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
                    let (act, sid, perm, interrupted) = {
                        let s = state.lock().unwrap_or_else(|p| p.into_inner());
                        let front = s.pending_permissions.front().map(|p| p.perm.clone());
                        let act = if front.is_some() {
                            "attention"
                        } else if s.working {
                            "working"
                        } else {
                            "idle"
                        };
                        (
                            act,
                            s.native_session_id.clone(),
                            front,
                            s.last_turn_interrupted,
                        )
                    };
                    ep.report_activity(&family, act, sid.as_deref(), perm.as_ref(), interrupted)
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

/// Ensures `child_exited` is always set if the stdout JSON-RPC reader thread exits unexpectedly.
pub(super) struct ReaderExitGuard(pub(super) Arc<Mutex<HostState>>);

impl Drop for ReaderExitGuard {
    fn drop(&mut self) {
        let mut s = self.0.lock().unwrap_or_else(|p| p.into_inner());
        crate::acp::out_of_memory::agent_output_ended(s.working);
        s.child_exited = true;
        s.working = false;
    }
}
