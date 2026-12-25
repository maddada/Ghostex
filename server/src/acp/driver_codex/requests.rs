//! What Codex asks for: approvals, questions and an MCP server's forms.

use super::*;

#[derive(Clone, Debug)]
pub(super) struct McpElicitationField {
    pub(super) key: String,
    field_type: String,
    multi_select: bool,
    /// Wire values corresponding 1:1 with the question's display `options` (so titled `oneOf`
    /// `[{ const, title }]` and legacy `enum` + `enumNames` send the wire value, never the display
    /// title).
    option_values: Vec<String>,
}

#[derive(Clone, Debug)]
pub(super) enum CodexRequestKind {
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
pub(super) struct PendingCodexRequest {
    pub(super) rpc_id: Value,
    pub(super) kind: CodexRequestKind,
    pub(super) tool_name: String,
    pub(super) summary: String,
    pub(super) tool_use_id: Option<String>,
    pub(super) reason: Option<String>,
    /// The Codex thread that asked (the lead's or a sub-agent's), from `params.threadId`.
    pub(super) thread_id: Option<String>,
}

impl PendingCodexRequest {
    pub(super) fn is_question(&self) -> bool {
        match &self.kind {
            CodexRequestKind::UserInput { .. } => true,
            CodexRequestKind::McpElicitation { questions, .. } => !questions.is_empty(),
            _ => false,
        }
    }

    pub(super) fn to_ghostex_prompt(&self) -> Value {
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

    pub(super) fn to_activity_permission(&self) -> PendingPermission {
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

/// Takes the pending requests the lead's turn leaves orphaned when it completes: its own and
/// those with no thread. A sub-agent's request stays: that thread can outlive the lead's turn.
pub(super) fn take_own_thread_requests(s: &mut CodexState) -> Vec<PendingCodexRequest> {
    let own = s.thread_id.clone();
    let (mine, others): (VecDeque<_>, VecDeque<_>) = s
        .pending_requests
        .drain(..)
        .partition(|req| req.thread_id.is_none() || own.is_none() || req.thread_id == own);
    s.pending_requests = others;
    mine.into_iter().collect()
}

// CDXC:NativeApprovals 2026-12-20 DECISION:
// Q2068: Skip permissions accepts Codex tool approvals automatically. Keep real
// questions and sign-ins, and leave the connector gateway's own rules in force.
// Codex reserves this marker for its own approvals. Match the empty form too,
// since a form we cannot render is not necessarily a request for permission.
pub(super) fn skip_codex_mcp_approval(state: &CodexState, params: &Value) -> bool {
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
pub(super) fn build_mcp_elicitation_questions(
    params: &Value,
) -> (Vec<McpElicitationField>, Vec<Value>) {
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

pub(super) fn build_mcp_elicitation_response(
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

pub(super) fn build_codex_user_input_answers(questions: &[Value], selections: &[Value]) -> Value {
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

pub(super) fn cancel_all_pending_codex(transport: &CodexTransport, state: &Mutex<CodexState>) {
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
