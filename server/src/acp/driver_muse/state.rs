//! What the Native Muse Code host knows about its session: the turn running, the approvals and
//! questions waiting, the live reply, the models, and the snapshot gxserver reads.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Map, Value};

use super::super::approval::AcpApprovalLevel;
use super::super::host::{GxserverEndpoint, PendingPermission};

/// The reasoning tiers MSP accepts (`ReasoningEffort`, a closed set), in order.
pub(super) const MUSE_EFFORTS: [&str; 8] = [
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];

/// One `approval/requested` or `userInput/requested` waiting on the user.
#[derive(Clone, Debug)]
pub(super) enum MusePending {
    Approval(Value),
    Question(Value),
}

impl MusePending {
    pub(super) fn is_question(&self) -> bool {
        matches!(self, MusePending::Question(_))
    }

    /// The `toolUseId` Ghostex cards are matched by: the waiting `toolCall` item.
    pub(super) fn item_id(&self) -> Option<&str> {
        let params = match self {
            MusePending::Approval(p) | MusePending::Question(p) => p,
        };
        params.get("itemId").and_then(Value::as_str)
    }

    /// The approval's (or question's) own stable id.
    pub(super) fn key(&self) -> Option<&str> {
        match self {
            MusePending::Approval(p) => p.get("approvalId").and_then(Value::as_str),
            MusePending::Question(p) => p.get("userInputId").and_then(Value::as_str),
        }
    }

    pub(super) fn to_ghostex_prompt(&self) -> Value {
        match self {
            MusePending::Approval(params) => approval_prompt(params),
            MusePending::Question(params) => question_prompt(params),
        }
    }

    pub(super) fn to_pending_permission(&self) -> PendingPermission {
        let prompt = self.to_ghostex_prompt();
        PendingPermission {
            rpc_id: json!(self.key().unwrap_or_default()),
            tool_name: prompt["tool"].as_str().unwrap_or("Muse Code").to_string(),
            summary: prompt["summary"].as_str().unwrap_or_default().to_string(),
            tool_use_id: self.item_id().map(str::to_string),
            reason: prompt["reason"].as_str().map(str::to_string),
            is_question: self.is_question(),
            options: Vec::new(),
            custom_prompt_override: Some(prompt),
        }
    }
}

/// The card text for an approval subject, in the host's own words where it gave them.
pub(super) fn approval_summary(params: &Value) -> String {
    let subject = &params["subject"];
    let field = |key: &str| {
        subject
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let raw_args = params
        .get("rawArgs")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default();
    match subject.get("kind").and_then(Value::as_str).unwrap_or("") {
        "shell" => field("command").unwrap_or(raw_args).to_string(),
        "fileAccess" => {
            let access = field("access").unwrap_or("access");
            match field("path") {
                Some(path) => format!("{access} {path}"),
                None => access.to_string(),
            }
        }
        "network" => {
            let host = field("host").unwrap_or("a network host");
            let mut text = host.to_string();
            if let Some(port) = subject.get("port").and_then(Value::as_u64) {
                text.push_str(&format!(":{port}"));
            }
            if let Some(protocol) = field("protocol") {
                text.push_str(&format!(" ({protocol})"));
            }
            text
        }
        "process" => field("target").unwrap_or(raw_args).to_string(),
        "unixSocket" => field("path").unwrap_or(raw_args).to_string(),
        _ => raw_args.to_string(),
    }
}

/// A Ghostex option kind for one MSP choice, from its decision and how long the grant lasts.
fn choice_kind(choice: &Value) -> &'static str {
    let decision = choice.get("decision").and_then(Value::as_str).unwrap_or("");
    let scope = choice
        .get("scope")
        .and_then(Value::as_str)
        .unwrap_or("once");
    match decision {
        "approved" if scope == "once" => "allow_once",
        "approved" | "approvedForSession" | "approvedPolicyAmendment" => "allow_always",
        "deniedPolicyAmendment" => "reject_always",
        _ => "reject_once",
    }
}

fn approval_prompt(params: &Value) -> Value {
    let tool = params
        .get("toolName")
        .and_then(Value::as_str)
        .or_else(|| params["subject"].get("toolName").and_then(Value::as_str))
        .unwrap_or("Muse Code");
    let options: Vec<Value> = params
        .get("availableChoices")
        .and_then(Value::as_array)
        .map(|choices| {
            choices
                .iter()
                .filter_map(|choice| {
                    let id = choice.get("choiceId").and_then(Value::as_str)?;
                    let label = choice
                        .get("label")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(id);
                    let mut option = json!({
                        "optionId": id,
                        "label": label,
                        "kind": choice_kind(choice),
                    });
                    if let Some(preview) = choice
                        .get("rulePreview")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                    {
                        option["description"] = json!(preview);
                    }
                    Some(option)
                })
                .collect()
        })
        .unwrap_or_default();
    let mut prompt = json!({
        "kind": "approval",
        "tool": tool,
        "summary": approval_summary(params),
        "toolUseId": params.get("itemId"),
        "options": options,
    });
    if let Some(reason) = params
        .get("reviewerReason")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        prompt["reason"] = json!(reason);
    }
    prompt
}

fn question_prompt(params: &Value) -> Value {
    let questions: Vec<Value> = params
        .get("questions")
        .and_then(Value::as_array)
        .map(|questions| {
            questions
                .iter()
                .map(|q| {
                    let options: Vec<Value> = q
                        .get("options")
                        .and_then(Value::as_array)
                        .map(|opts| {
                            opts.iter()
                                .filter_map(|opt| {
                                    let label = opt.get("label").and_then(Value::as_str)?;
                                    let mut row = json!({ "label": label });
                                    if let Some(desc) = opt
                                        .get("description")
                                        .and_then(Value::as_str)
                                        .filter(|s| !s.trim().is_empty())
                                    {
                                        row["description"] = json!(desc);
                                    }
                                    Some(row)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    json!({
                        "question": q.get("question").and_then(Value::as_str).unwrap_or("Choose an option."),
                        "header": q.get("header").and_then(Value::as_str).unwrap_or("Question"),
                        "multiSelect": q.get("selection").and_then(Value::as_str).is_some_and(|s| s.starts_with("multi")),
                        "allowCustom": true,
                        "options": options,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    json!({
        "kind": "question",
        "tool": params.get("toolName").and_then(Value::as_str).unwrap_or("Question"),
        "toolUseId": params.get("itemId"),
        "questions": questions,
    })
}

/// One model row from `model/list`.
#[derive(Clone, Debug)]
pub(super) struct MuseModel {
    pub(super) id: String,
    pub(super) label: String,
    pub(super) provider: Option<String>,
    pub(super) context_window: Option<u64>,
    pub(super) efforts: Vec<String>,
    pub(super) default_effort: Option<String>,
}

pub(super) struct MuseState {
    pub(super) native_session_id: Option<String>,
    pub(super) muse_session_path: Option<String>,
    pub(super) transcript_path: Option<PathBuf>,
    pub(super) child_pid: u32,
    pub(super) working: bool,
    pub(super) is_compacting: bool,
    pub(super) active_turn_id: Option<String>,
    pub(super) last_turn_interrupted: bool,
    /// `None` under Keep default: every request Muse Code asks about goes to the user.
    pub(super) approval_level: Option<AcpApprovalLevel>,
    pub(super) read_only: bool,
    pub(super) current_model: Option<String>,
    pub(super) current_effort: Option<String>,
    pub(super) models: Vec<MuseModel>,
    pub(super) pending: VecDeque<MusePending>,
    pub(super) live_stream_text: String,
    pub(super) live_stream_started_at: Option<String>,
    pub(super) live_thought_text: String,
    pub(super) live_thought_started_at: Option<String>,
    pub(super) live_tool_label: Option<String>,
    pub(super) live_tool_detail: Option<String>,
    pub(super) live_tool_started_at: Option<String>,
    pub(super) compacting_started_at: Option<String>,
    pub(super) usage_used_tokens: Option<u64>,
    pub(super) usage_window_size: Option<u64>,
    pub(super) session_title: Option<String>,
    pub(super) last_error: Option<String>,
    pub(super) last_event_at_ms: i64,
    pub(super) child_exited: bool,
    /// The first user row of each turn, which the transcript's lifecycle lines name.
    pub(super) turn_user_rows: HashMap<String, String>,
}

impl MuseState {
    pub(super) fn new(
        approval_level: Option<AcpApprovalLevel>,
        read_only: bool,
        child_pid: u32,
    ) -> Self {
        Self {
            native_session_id: None,
            muse_session_path: None,
            transcript_path: None,
            child_pid,
            working: false,
            is_compacting: false,
            active_turn_id: None,
            last_turn_interrupted: false,
            approval_level,
            read_only,
            current_model: None,
            current_effort: None,
            models: Vec::new(),
            pending: VecDeque::new(),
            live_stream_text: String::new(),
            live_stream_started_at: None,
            live_thought_text: String::new(),
            live_thought_started_at: None,
            live_tool_label: None,
            live_tool_detail: None,
            live_tool_started_at: None,
            compacting_started_at: None,
            usage_used_tokens: None,
            usage_window_size: None,
            session_title: None,
            last_error: None,
            last_event_at_ms: 0,
            child_exited: false,
            turn_user_rows: HashMap::new(),
        }
    }

    pub(super) fn clear_live_turn_output(&mut self) {
        self.live_stream_text.clear();
        self.live_stream_started_at = None;
        self.live_thought_text.clear();
        self.live_thought_started_at = None;
        self.live_tool_label = None;
        self.live_tool_detail = None;
        self.live_tool_started_at = None;
    }

    /// Read a `session` object (`session/start`, `session/resume`, `session/started`).
    pub(super) fn apply_session(&mut self, session: &Value) {
        if let Some(id) = session.get("sessionId").and_then(Value::as_str) {
            self.native_session_id = Some(id.to_string());
        }
        if let Some(path) = session.get("path").and_then(Value::as_str) {
            self.muse_session_path = Some(path.to_string());
        }
        if let Some(model) = session
            .get("modelId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            self.current_model = Some(model.to_string());
        }
        if let Some(title) = session
            .get("name")
            .or_else(|| session.get("title"))
            .or_else(|| session.get("generatedName"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.session_title = Some(title.to_string());
        }
        match session.get("activeTurnId").and_then(Value::as_str) {
            Some(turn) => {
                self.active_turn_id = Some(turn.to_string());
                self.working = true;
            }
            None if session.get("activeTurnId").is_some() => {
                self.active_turn_id = None;
                self.working = false;
            }
            None => {}
        }
    }

    pub(super) fn apply_model_list(&mut self, result: &Value) {
        let Some(rows) = result.get("models").and_then(Value::as_array) else {
            return;
        };
        let mut models = Vec::with_capacity(rows.len());
        for row in rows {
            let Some(id) = row
                .get("modelId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let efforts: Vec<String> = row
                .get("variants")
                .and_then(Value::as_array)
                .map(|tiers| {
                    tiers
                        .iter()
                        .filter_map(|t| t.as_str().or_else(|| t.get("tier")?.as_str()))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            models.push(MuseModel {
                id: id.to_string(),
                label: row
                    .get("displayLabel")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(id)
                    .to_string(),
                provider: row
                    .get("providerId")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                context_window: row.get("contextLimit").and_then(Value::as_u64),
                efforts,
                default_effort: row
                    .get("defaultReasoningEffort")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
            if row.get("isActive").and_then(Value::as_bool) == Some(true) {
                self.current_model = Some(id.to_string());
            }
        }
        if self.current_model.is_none() {
            self.current_model = rows
                .iter()
                .find(|r| r.get("isDefault").and_then(Value::as_bool) == Some(true))
                .and_then(|r| r.get("modelId").and_then(Value::as_str))
                .map(str::to_string);
        }
        self.models = models;
        if self.usage_window_size.is_none() {
            self.usage_window_size = self.current_model_row().and_then(|m| m.context_window);
        }
    }

    pub(super) fn current_model_row(&self) -> Option<&MuseModel> {
        let current = self.current_model.as_deref()?;
        self.models.iter().find(|m| m.id == current)
    }

    /// The model a picker value names: an exact id, then a case-blind id or label.
    pub(super) fn resolve_model(&self, wanted: &str) -> Option<MuseModel> {
        let wanted = wanted.trim();
        self.models
            .iter()
            .find(|m| m.id == wanted)
            .or_else(|| {
                self.models.iter().find(|m| {
                    m.id.eq_ignore_ascii_case(wanted) || m.label.eq_ignore_ascii_case(wanted)
                })
            })
            .cloned()
    }

    fn effort_choices(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for model in &self.models {
            for effort in &model.efforts {
                if !out.contains(effort) {
                    out.push(effort.clone());
                }
            }
        }
        if out.is_empty() {
            out = MUSE_EFFORTS.iter().map(|s| (*s).to_string()).collect();
        }
        out
    }

    fn available_models_json(&self) -> Value {
        Value::Array(
            self.models
                .iter()
                .map(|m| {
                    json!({
                        "modelId": m.id,
                        "id": m.id,
                        "name": m.label,
                        "provider": m.provider,
                        "contextWindow": m.context_window,
                        "supportedReasoningEfforts": m.efforts,
                    })
                })
                .collect(),
        )
    }

    /// The lineup the chat's model and effort pickers draw (`modelCatalog`, read generically by
    /// `session_chat_options/detection.rs`).
    fn model_catalog_json(&self) -> Value {
        if self.models.is_empty() {
            return Value::Null;
        }
        let models: Vec<Value> = self
            .models
            .iter()
            .map(|m| {
                let mut row = json!({
                    "value": m.id,
                    "label": m.label,
                    "efforts": m.efforts,
                    "contextWindow": m.context_window,
                });
                if self.current_model.as_deref() == Some(m.id.as_str()) {
                    row["default"] = json!(true);
                }
                row
            })
            .collect();
        let mut effort_labels = Map::new();
        for effort in self.effort_choices() {
            let label = crate::agent_model_catalog::effort_display_label(&effort);
            effort_labels.insert(effort, Value::String(label));
        }
        json!({
            "schemaVersion": 1,
            "updatedAt": "2026-11-29",
            "effortLabels": Value::Object(effort_labels),
            "agents": {
                "muse": {
                    "name": "Muse Code",
                    "efforts": self.effort_choices(),
                    "defaultEffort": self.current_model_row().and_then(|m| m.default_effort.clone()),
                    "models": models,
                },
            },
        })
    }

    fn live_activity_json(&self) -> Value {
        if self.is_compacting {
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

    pub(super) fn transcript_path_string(&self) -> Option<String> {
        self.transcript_path
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
    }

    pub(super) fn level(&self) -> AcpApprovalLevel {
        self.approval_level.unwrap_or(AcpApprovalLevel::Ask)
    }

    pub(super) fn snapshot_json(&self) -> Value {
        let level = self.level();
        json!({
            "family": "muse",
            "nativeSessionId": self.native_session_id,
            "working": self.working || self.is_compacting,
            "model": self.current_model,
            "effort": self.current_effort,
            "mode": level.as_str(),
            "modeLabel": level.label(),
            "approvalLevel": level.as_str(),
            "nativeMode": Value::Null,
            "nativeAutoActive": false,
            "nativeAutoAvailable": false,
            "availableModels": self.available_models_json(),
            "modelCatalog": self.model_catalog_json(),
            "availableModes": [],
            "configOptions": [],
            "pendingPermission": self.pending.front().map(MusePending::to_ghostex_prompt),
            "pendingPermissionCount": self.pending.len(),
            "liveActivity": self.live_activity_json(),
            "contextUsage": self.context_usage_json(),
            "sessionTitle": self.session_title,
            "lastError": self.last_error.as_ref().map(|message| json!({ "message": message, "code": Value::Null })),
            "lastEventAtMs": self.last_event_at_ms,
            "transcriptPath": self.transcript_path_string(),
            "childPid": self.child_pid,
            "childExited": self.child_exited,
        })
    }
}

/// Reports the session's activity (working, waiting on the user, idle) to gxserver, coalescing
/// bursts and retrying a failed report a few times.
#[derive(Clone)]
pub(super) struct MuseActivityReporter {
    tx: Option<mpsc::Sender<()>>,
}

impl MuseActivityReporter {
    pub(super) fn start(endpoint: Option<GxserverEndpoint>, state: Arc<Mutex<MuseState>>) -> Self {
        let Some(ep) = endpoint else {
            return Self { tx: None };
        };
        let (tx, rx) = mpsc::channel::<()>();
        thread::spawn(move || {
            let read_state = || {
                let s = state.lock().unwrap_or_else(|p| p.into_inner());
                let front = s.pending.front().map(MusePending::to_pending_permission);
                let act = if front.is_some() {
                    "attention"
                } else if s.working || s.is_compacting {
                    "working"
                } else {
                    "idle"
                };
                let stop_err = (!s.working && !s.is_compacting && front.is_none())
                    .then(|| s.last_error.clone())
                    .flatten();
                (
                    act,
                    s.native_session_id.clone(),
                    s.transcript_path_string(),
                    front,
                    s.last_turn_interrupted,
                    stop_err,
                )
            };
            while rx.recv().is_ok() {
                while rx.try_recv().is_ok() {}
                let (act, sid, path, perm, interrupted, stop_err) = read_state();
                let mut ok = ep.report_activity_with_error(
                    "muse",
                    act,
                    sid.as_deref(),
                    path.as_deref(),
                    perm.as_ref(),
                    interrupted,
                    stop_err.as_deref(),
                );
                for delay_ms in [500u64, 1_000, 2_000] {
                    if ok {
                        break;
                    }
                    match rx.recv_timeout(Duration::from_millis(delay_ms)) {
                        Ok(()) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            let (act, sid, path, perm, interrupted, stop_err) = read_state();
                            ok = ep.report_activity_with_error(
                                "muse",
                                act,
                                sid.as_deref(),
                                path.as_deref(),
                                perm.as_ref(),
                                interrupted,
                                stop_err.as_deref(),
                            );
                        }
                    }
                }
            }
        });
        Self { tx: Some(tx) }
    }

    pub(super) fn sync(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(());
        }
    }
}
