//! The MSP view stream of the Native Muse Code session: live reply text, tool activity, the
//! approvals and questions the user answers, and the transcript rows the chat reads.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};
use tokio::sync::broadcast::error::RecvError;

use super::super::approval::AcpApprovalLevel;
use super::super::host::{append_bounded, now_iso_rfc3339, now_ms, LIVE_STREAM_MAX_CHARS};
use super::mirror;
use super::state::{MuseActivityReporter, MusePending, MuseState};
use super::wire::MuseWire;

/// What Ghostex does with one approval on its own, before (or instead of) asking the user.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AutoDecision {
    Approve(String),
    Reject(String),
    Ask,
}

/// The subject kinds MSP documents; any other kind is always shown and never decided by Ghostex.
const KNOWN_SUBJECT_KINDS: [&str; 6] = [
    "shell",
    "fileAccess",
    "network",
    "unixSocket",
    "process",
    "tool",
];

fn choice_with(params: &Value, wanted: impl Fn(&str, &str) -> bool) -> Option<String> {
    params
        .get("availableChoices")
        .and_then(Value::as_array)?
        .iter()
        .find(|c| {
            wanted(
                c.get("decision").and_then(Value::as_str).unwrap_or(""),
                c.get("scope").and_then(Value::as_str).unwrap_or("once"),
            )
        })
        .and_then(|c| c.get("choiceId").and_then(Value::as_str))
        .map(str::to_string)
}

/// The offered one-time approval (never a session or saved grant, so Ghostex writes no rules
/// into Muse Code's own policy store).
pub(super) fn approve_once_choice(params: &Value) -> Option<String> {
    choice_with(params, |decision, scope| {
        decision == "approved" && scope == "once"
    })
}

/// The offered grant for the rest of the session (Ghostex's "Always allow in session").
pub(super) fn session_choice(params: &Value) -> Option<String> {
    choice_with(params, |decision, scope| {
        decision == "approvedForSession" || (decision == "approved" && scope == "session")
    })
}

pub(super) fn reject_choice(params: &Value) -> Option<String> {
    choice_with(params, |decision, _| decision == "denied")
        .or_else(|| choice_with(params, |decision, _| decision == "abort"))
}

/// A workspace-relative path (MSP sends paths inside the workspace relative to it) that does not
/// climb out of it.
fn path_stays_in_workspace(path: &str) -> bool {
    let path = path.trim();
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('~')
        && !path.contains('\\')
        && !(path.len() > 1 && path.as_bytes()[1] == b':')
        && path.split('/').all(|part| part != "..")
}

/// CDXC:NativeApprovals 2026-11-29 WHY: Muse Code already asks only about what its own policy and
/// sandbox do not allow, so Ghostex decides on its own only where the Mode menu says to: Full
/// access approves a known kind once, Auto-edits approves a write inside the workspace once, and
/// `--read-only` refuses anything but a read. A protected write (Muse's own guard) and a subject
/// kind MSP does not document always go to the user, as MSP requires.
pub(super) fn auto_decision(
    level: Option<AcpApprovalLevel>,
    read_only: bool,
    params: &Value,
) -> AutoDecision {
    let subject = &params["subject"];
    let kind = subject.get("kind").and_then(Value::as_str).unwrap_or("");
    let access = subject.get("access").and_then(Value::as_str).unwrap_or("");
    let is_read = kind == "fileAccess" && access == "read";
    if read_only && !is_read {
        return match reject_choice(params) {
            Some(choice) => AutoDecision::Reject(choice),
            None => AutoDecision::Ask,
        };
    }
    if params.get("protectedWrite").and_then(Value::as_bool) == Some(true)
        || !KNOWN_SUBJECT_KINDS.contains(&kind)
    {
        return AutoDecision::Ask;
    }
    let approve = match level {
        Some(AcpApprovalLevel::FullAccess) => true,
        Some(AcpApprovalLevel::AutoEdits) => {
            kind == "fileAccess"
                && access == "write"
                && subject
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(path_stays_in_workspace)
        }
        _ => false,
    };
    match approve.then(|| approve_once_choice(params)).flatten() {
        Some(choice) => AutoDecision::Approve(choice),
        None => AutoDecision::Ask,
    }
}

/// Send `approval/decide` for the approval in `params` with `choice_id`.
pub(super) fn decide(
    wire: &Arc<MuseWire>,
    params: &Value,
    choice_id: &str,
    feedback: Option<&str>,
) {
    let mut body = json!({
        "sessionId": params.get("sessionId"),
        "commandId": wire.command_id(),
        "approvalId": params.get("approvalId"),
        "requirementId": params.get("currentRequirementId"),
        "choiceId": choice_id,
    });
    if let Some(text) = feedback.map(str::trim).filter(|s| !s.is_empty()) {
        body["feedback"] = json!(text);
    }
    wire.request_detached("approval/decide", body, |err| {
        eprintln!("[Native] Muse Code refused an approval answer: {err}");
    });
}

struct EventLoop {
    wire: Arc<MuseWire>,
    state: Arc<Mutex<MuseState>>,
    activity: MuseActivityReporter,
    item_kinds: HashMap<String, String>,
}

/// Follow the session's view stream until the connection closes.
pub(super) fn spawn_event_loop(
    wire: Arc<MuseWire>,
    state: Arc<Mutex<MuseState>>,
    activity: MuseActivityReporter,
) {
    let mut rx = wire.subscribe();
    let mut ev = EventLoop {
        wire: wire.clone(),
        state,
        activity,
        item_kinds: HashMap::new(),
    };
    wire.spawn(async move {
        loop {
            match rx.recv().await {
                Ok(note) => {
                    let params = note.params.map(Value::Object).unwrap_or(Value::Null);
                    ev.handle(&note.method, &params);
                }
                Err(RecvError::Lagged(missed)) => {
                    eprintln!("[Native] Muse Code view stream skipped {missed} events.");
                }
                Err(RecvError::Closed) => break,
            }
        }
        {
            let mut s = ev.state.lock().unwrap_or_else(|p| p.into_inner());
            crate::acp::out_of_memory::agent_output_ended(s.working);
            s.child_exited = true;
            s.working = false;
            s.is_compacting = false;
        }
        ev.activity.sync();
    });
}

impl EventLoop {
    fn lock(&self) -> std::sync::MutexGuard<'_, MuseState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn handle(&mut self, method: &str, params: &Value) {
        {
            let mut s = self.lock();
            let ours = match (
                params.get("sessionId").and_then(Value::as_str),
                &s.native_session_id,
            ) {
                (Some(sid), Some(own)) => sid == own,
                _ => true,
            };
            if !ours {
                return;
            }
            s.last_event_at_ms = now_ms();
        }
        if matches!(method, "item/started" | "item/completed") {
            crate::acp::screen_input::watch(&json!({ "method": method, "params": params }));
        }
        let changed = match method {
            "session/started" => {
                if let Some(session) = params.get("session") {
                    self.lock().apply_session(session);
                }
                true
            }
            "session/modelChanged" => {
                let model = params
                    .get("modelId")
                    .or_else(|| params.pointer("/model/modelId"))
                    .and_then(Value::as_str);
                if let Some(model) = model {
                    self.lock().current_model = Some(model.to_string());
                }
                true
            }
            "session/nameChanged" => {
                if let Some(name) = params
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.lock().session_title = Some(name.to_string());
                }
                true
            }
            "session/contextUsage" => {
                let mut s = self.lock();
                s.usage_used_tokens = params.get("usedTokens").and_then(Value::as_u64);
                if let Some(window) = params.get("windowTokens").and_then(Value::as_u64) {
                    s.usage_window_size = Some(window);
                }
                true
            }
            "turn/started" => {
                let mut s = self.lock();
                s.working = true;
                s.active_turn_id = params
                    .get("turnId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                s.last_error = None;
                s.last_turn_interrupted = false;
                s.clear_live_turn_output();
                true
            }
            "turn/completed" => {
                self.turn_completed(params);
                true
            }
            "item/started" | "item/updated" => {
                if let Some(item) = params.get("item") {
                    self.item_live(item);
                }
                true
            }
            "item/delta" => self.item_delta(params),
            "item/completed" => {
                if let Some(item) = params.get("item") {
                    self.item_completed(item);
                }
                true
            }
            "approval/requested" => {
                self.approval_requested(params);
                true
            }
            "approval/updated" => {
                self.approval_updated(params);
                true
            }
            "approval/resolved" => {
                let id = params.get("approvalId").and_then(Value::as_str);
                self.drop_pending(id);
                true
            }
            "userInput/requested" => {
                let mut s = self.lock();
                let id = params.get("userInputId").and_then(Value::as_str);
                if id.is_some() && !s.pending.iter().any(|p| p.key() == id) {
                    s.pending.push_back(MusePending::Question(params.clone()));
                }
                true
            }
            "userInput/settled" => {
                let id = params.get("userInputId").and_then(Value::as_str);
                self.drop_pending(id);
                true
            }
            _ => false,
        };
        if changed {
            self.activity.sync();
        }
    }

    fn drop_pending(&self, id: Option<&str>) {
        if let Some(id) = id {
            self.lock().pending.retain(|p| p.key() != Some(id));
        }
    }

    fn approval_requested(&self, params: &Value) {
        let (level, read_only) = {
            let s = self.lock();
            (s.approval_level, s.read_only)
        };
        match auto_decision(level, read_only, params) {
            AutoDecision::Approve(choice) | AutoDecision::Reject(choice) => {
                decide(&self.wire, params, &choice, None);
            }
            AutoDecision::Ask => {
                let mut s = self.lock();
                let id = params.get("approvalId").and_then(Value::as_str);
                if let Some(existing) = s.pending.iter_mut().find(|p| p.key() == id) {
                    *existing = MusePending::Approval(params.clone());
                } else {
                    s.pending.push_back(MusePending::Approval(params.clone()));
                }
            }
        }
    }

    /// A multi-stage approval moved to its next stage: refresh the card's choices and subject.
    fn approval_updated(&self, params: &Value) {
        let id = params.get("approvalId").and_then(Value::as_str);
        let mut s = self.lock();
        if let Some(MusePending::Approval(existing)) = s.pending.iter_mut().find(|p| p.key() == id)
        {
            for key in ["availableChoices", "currentRequirementId", "subject"] {
                if let Some(value) = params.get(key) {
                    existing[key] = value.clone();
                }
            }
        }
    }

    fn item_live(&mut self, item: &Value) {
        let Some(id) = item.get("itemId").and_then(Value::as_str) else {
            return;
        };
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
        self.item_kinds.insert(id.to_string(), kind.to_string());
        let mut s = self.lock();
        match kind {
            "agentMessage" => {
                if s.live_stream_started_at.is_none() {
                    s.live_stream_started_at = Some(now_iso_rfc3339());
                }
            }
            "reasoning" => {
                if s.live_thought_started_at.is_none() {
                    s.live_thought_started_at = Some(now_iso_rfc3339());
                }
            }
            "toolCall" => {
                let label = item
                    .get("bashTitle")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("tool").and_then(Value::as_str))
                    .unwrap_or("Tool");
                s.live_tool_label = Some(label.to_string());
                s.live_tool_detail = item
                    .get("statusLine")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if s.live_tool_started_at.is_none() {
                    s.live_tool_started_at = Some(now_iso_rfc3339());
                }
            }
            "compaction" if item.get("status").and_then(Value::as_str) == Some("inProgress") => {
                s.is_compacting = true;
                s.compacting_started_at = Some(now_iso_rfc3339());
            }
            _ => {}
        }
    }

    fn item_delta(&mut self, params: &Value) -> bool {
        let (Some(id), Some(field), Some(delta)) = (
            params.get("itemId").and_then(Value::as_str),
            params.get("field").and_then(Value::as_str),
            params.get("delta").and_then(Value::as_str),
        ) else {
            return false;
        };
        let kind = self.item_kinds.get(id).map(String::as_str).unwrap_or("");
        let mut s = self.lock();
        match (kind, field) {
            ("agentMessage", "text") | ("", "text") => {
                if s.live_stream_started_at.is_none() {
                    s.live_stream_started_at = Some(now_iso_rfc3339());
                }
                append_bounded(&mut s.live_stream_text, delta, LIVE_STREAM_MAX_CHARS);
                true
            }
            ("reasoning", f) if f.starts_with("summary") => {
                if s.live_thought_started_at.is_none() {
                    s.live_thought_started_at = Some(now_iso_rfc3339());
                }
                append_bounded(&mut s.live_thought_text, delta, LIVE_STREAM_MAX_CHARS);
                true
            }
            _ => false,
        }
    }

    fn item_completed(&mut self, item: &Value) {
        let id = item.get("itemId").and_then(Value::as_str).unwrap_or("");
        self.item_kinds.remove(id);
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("");
        let now = now_ms();
        let mut s = self.lock();
        let Some(path) = s.transcript_path.clone() else {
            return;
        };
        let rows = mirror::append_item(&path, item, now);
        match kind {
            "userMessage" => {
                let turn = item
                    .get("turnId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let (Some(turn), Some(row_id)) = (turn, rows.first().cloned()) {
                    if !s.turn_user_rows.contains_key(&turn) {
                        s.turn_user_rows.insert(turn.clone(), row_id.clone());
                        if s.active_turn_id.as_deref() == Some(turn.as_str()) {
                            mirror::append_lifecycle(&path, "working", &row_id, now);
                        }
                    }
                }
            }
            "agentMessage" => {
                s.live_stream_text.clear();
                s.live_stream_started_at = None;
            }
            "reasoning" => {
                s.live_thought_text.clear();
                s.live_thought_started_at = None;
            }
            "toolCall" => {
                s.live_tool_label = None;
                s.live_tool_detail = None;
                s.live_tool_started_at = None;
            }
            "compaction" => {
                s.is_compacting = false;
                s.compacting_started_at = None;
            }
            _ => {}
        }
    }

    fn turn_completed(&self, params: &Value) {
        let turn = params.get("turnId").and_then(Value::as_str).unwrap_or("");
        let terminal = params
            .get("terminal")
            .and_then(Value::as_str)
            .unwrap_or("completed");
        let now = now_ms();
        let mut s = self.lock();
        if s.active_turn_id
            .as_deref()
            .is_none_or(|active| active == turn)
        {
            s.working = false;
            s.active_turn_id = None;
            s.clear_live_turn_output();
        }
        let interrupted = matches!(terminal, "interrupted" | "cancelled")
            || (s.last_turn_interrupted && terminal == "failed");
        s.last_turn_interrupted = interrupted;
        s.last_error = (!interrupted && terminal == "failed").then(|| {
            params
                .pointer("/error/message")
                .and_then(Value::as_str)
                .or_else(|| params.get("reason").and_then(Value::as_str))
                .unwrap_or("Muse Code could not finish this turn.")
                .to_string()
        });
        s.pending.retain(|p| {
            let params = match p {
                MusePending::Approval(v) | MusePending::Question(v) => v,
            };
            params.get("turnId").and_then(Value::as_str) != Some(turn)
        });
        if let (Some(path), Some(row)) = (s.transcript_path.clone(), s.turn_user_rows.get(turn)) {
            let state = if interrupted {
                "interrupted"
            } else {
                "completed"
            };
            mirror::append_lifecycle(&path, state, row, now);
        }
    }
}
