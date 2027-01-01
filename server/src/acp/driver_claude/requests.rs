//! What Claude asks for: approvals and questions, and the answers it gets back.

use super::*;

#[derive(Clone, Debug)]
pub(super) struct PendingClaudeRequest {
    pub(super) request_id: String,
    pub(super) tool_name: String,
    pub(super) summary: String,
    pub(super) tool_use_id: Option<String>,
    pub(super) raw_input: Value,
    pub(super) reason: Option<String>,
    pub(super) is_question: bool,
    /// What an MCP server asked through Claude, when that is the question.
    pub(super) elicitation: Option<elicitation::ClaudeElicitation>,
}

impl PendingClaudeRequest {
    pub(super) fn to_ghostex_prompt(&self) -> Value {
        if let Some(elicitation) = self.elicitation.as_ref() {
            return elicitation.to_ghostex_prompt(self.tool_use_id.as_deref());
        }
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
        // Claude's own words for what a command is for.
        if self.raw_input.get("command").is_some_and(Value::is_string) {
            if let Some(note) = self.raw_input.get("description").and_then(Value::as_str) {
                prompt["note"] = json!(note);
            }
        }
        prompt
    }

    pub(super) fn to_activity_permission(&self) -> PendingPermission {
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

pub(super) fn synthetic_acp_params_for_claude(tool_name: &str, input: &Value) -> Value {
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

pub(super) fn build_ask_user_answers(raw_input: &Value, selections: &[Value]) -> Option<Value> {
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

pub(super) fn cancel_all_pending_claude(transport: &ClaudeTransport, state: &Mutex<ClaudeState>) {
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
