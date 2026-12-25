//! Permission requests and questions waiting for an answer.

use super::*;

#[derive(Clone, Debug)]
pub(in crate::acp) struct PendingPermission {
    pub(in crate::acp) rpc_id: Value,
    pub(in crate::acp) tool_name: String,
    pub(in crate::acp) summary: String,
    pub(in crate::acp) tool_use_id: Option<String>,
    pub(in crate::acp) reason: Option<String>,
    pub(in crate::acp) is_question: bool,
    pub(in crate::acp) options: Vec<AcpPermissionOption>,
    pub(in crate::acp) custom_prompt_override: Option<Value>,
}

impl PendingPermission {
    pub(in crate::acp) fn to_ghostex_prompt(&self) -> Value {
        if let Some(custom) = &self.custom_prompt_override {
            return custom.clone();
        }
        if self.is_question {
            return json!({
                "kind": "question",
                "toolUseId": self.tool_use_id,
                "questions": [{
                    "question": if self.tool_name.trim().is_empty() { "Choose an option." } else { self.tool_name.as_str() },
                    "header": "Question",
                    "multiSelect": false,
                    "allowCustom": false,
                    "options": self.options.iter().map(|opt| json!({
                        "label": if opt.name.trim().is_empty() { opt.option_id.as_str() } else { opt.name.as_str() },
                    })).collect::<Vec<_>>(),
                }],
            });
        }
        let mut prompt = json!({
            "kind": "approval",
            "tool": self.tool_name,
            "summary": self.summary,
            "toolUseId": self.tool_use_id,
            "options": self.options.iter().map(|opt| json!({
                "optionId": opt.option_id,
                "label": opt.name,
                "kind": opt.kind,
            })).collect::<Vec<_>>(),
        });
        if let Some(reason) = self.reason.as_deref().filter(|s| !s.trim().is_empty()) {
            prompt["reason"] = json!(reason);
        }
        prompt
    }

    pub(super) fn resolve_question_option_id(&self, selections: &[Value]) -> Option<String> {
        let first = selections.first()?;
        if let Some(indices) = first.get("indices").and_then(Value::as_array) {
            if let Some(idx) = indices.first().and_then(Value::as_u64) {
                if let Some(opt) = self.options.get(idx as usize) {
                    return Some(opt.option_id.clone());
                }
            }
        }
        if let Some(other) = first
            .get("other")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if let Some(opt) = self
                .options
                .iter()
                .find(|opt| opt.option_id == other || opt.name.eq_ignore_ascii_case(other))
            {
                return Some(opt.option_id.clone());
            }
        }
        None
    }

    pub(super) fn resolve_option_id(
        &self,
        explicit_option_id: Option<&str>,
        decision: &str,
    ) -> Option<String> {
        if let Some(id) = explicit_option_id.filter(|s| !s.is_empty()) {
            if self.options.iter().any(|opt| opt.option_id == id) {
                return Some(id.to_string());
            }
        }
        let normalized = decision.trim().to_ascii_lowercase();
        let (is_deny, wanted_kinds): (bool, &[&str]) = match normalized.as_str() {
            "allow" | "allow_once" | "1" | "y" | "yes" => (false, &["allow_once", "allow_always"]),
            "always" | "allow_always" | "2" => (false, &["allow_always", "allow_once"]),
            "deny" | "reject" | "reject_once" | "escape" | "cancel" | "\x1b" | "n" | "no" => {
                (true, &["reject_once", "reject_always"])
            }
            "reject_always" => (true, &["reject_always", "reject_once"]),
            _ => (false, &["allow_once"]),
        };
        for kind in wanted_kinds {
            if let Some(opt) = self.options.iter().find(|opt| opt.kind == *kind) {
                return Some(opt.option_id.clone());
            }
        }
        if is_deny {
            // Never fall back to an allow option on deny/reject; caller responds with `cancelled`.
            return None;
        }
        self.options
            .iter()
            .find(|opt| !opt.kind.starts_with("reject"))
            .map(|opt| opt.option_id.clone())
    }
}

#[derive(Clone, Debug)]
pub(super) struct HostPendingPermission {
    pub(super) perm: PendingPermission,
    pub(super) elicitation: Option<super::elicitation::PendingElicitation>,
    pub(super) omp_elicitation: Option<super::omp_elicitation::ElicitationMeta>,
}

impl HostPendingPermission {
    pub(super) fn from_permission(perm: PendingPermission) -> Self {
        Self {
            perm,
            elicitation: None,
            omp_elicitation: None,
        }
    }

    pub(super) fn from_elicitation(
        rpc_id: Value,
        tool_use_id: String,
        elicitation: super::elicitation::PendingElicitation,
    ) -> Self {
        let prompt = elicitation.to_ghostex_prompt(Some(&tool_use_id));
        let title = elicitation.title().to_string();
        Self {
            perm: PendingPermission {
                rpc_id,
                tool_name: title.clone(),
                summary: title,
                tool_use_id: Some(tool_use_id),
                reason: None,
                is_question: true,
                options: Vec::new(),
                custom_prompt_override: Some(prompt),
            },
            elicitation: Some(elicitation),
            omp_elicitation: None,
        }
    }

    pub(super) fn from_omp_elicitation(
        perm: PendingPermission,
        meta: super::omp_elicitation::ElicitationMeta,
    ) -> Self {
        Self {
            perm,
            elicitation: None,
            omp_elicitation: Some(meta),
        }
    }

    pub(super) fn cancel_response(&self) -> Value {
        if self.elicitation.is_some() || self.omp_elicitation.is_some() {
            json!({ "action": "cancel" })
        } else {
            json!({ "outcome": { "outcome": "cancelled" } })
        }
    }
}

/// CDXC:SessionChat 2026-11-28 WHY:
/// agy (1.5.18) streams a sub-agent's calls that need an approval under the lead's session, with the
/// child's conversation id before a colon in the call id (`<child>:call_…`). They lit the lead's live
/// "Running …" line as if the lead ran them. The approval prompt still reaches the user; the child's
/// work shows in the Subagents menu and its own transcript (session_chat_antigravity_fleet.rs).
pub(super) fn is_antigravity_child_tool_call(state: &Mutex<HostState>, update: &Value) -> bool {
    let Some((child, _)) = update
        .get("toolCallId")
        .and_then(Value::as_str)
        .and_then(|id| id.split_once(':'))
    else {
        return false;
    };
    if !crate::session_chat_antigravity_mirror::is_safe_antigravity_session_id(child) {
        return false;
    }
    let s = state.lock().unwrap_or_else(|p| p.into_inner());
    s.family == "antigravity" && s.native_session_id.as_deref() != Some(child)
}

pub(super) fn parse_permission_request(rpc_id: Value, params: &Value) -> PendingPermission {
    let tool_call = params.get("toolCall").unwrap_or(&Value::Null);
    let tool_use_id = tool_call
        .get("toolCallId")
        .and_then(Value::as_str)
        .map(str::to_string);
    let is_question = tool_use_id
        .as_deref()
        .is_some_and(|id| id.starts_with("interaction_") || id.starts_with("clarify-"));
    let tool_name = if is_question {
        tool_call
            .get("title")
            .or_else(|| tool_call.pointer("/rawInput/question"))
            .or_else(|| tool_call.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("Question")
            .to_string()
    } else {
        super::hermes::extract_permission_tool_name(tool_call).unwrap_or_else(|| {
            tool_call
                .get("name")
                .or_else(|| tool_call.get("kind"))
                .or_else(|| tool_call.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("Tool")
                .to_string()
        })
    };
    let summary = tool_call
        .get("rawInput")
        .and_then(|v| {
            [
                "command",
                "CommandLine",
                "file_path",
                "filePath",
                "path",
                "Path",
                "target_path",
                "targetPath",
                "TargetFile",
                "AbsolutePath",
            ]
            .iter()
            .find_map(|key| v.get(*key).and_then(Value::as_str))
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| super::hermes::extract_permission_summary(tool_call))
            .or_else(|| {
                tool_call
                    .pointer("/locations/0/path")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
            })
            .or_else(|| serde_json::to_string(v).ok())
        })
        .or_else(|| super::hermes::extract_permission_summary(tool_call))
        .or_else(|| {
            tool_call
                .pointer("/locations/0/path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| tool_name.clone());
    let options = params
        .get("options")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let option_id = item.get("optionId").and_then(Value::as_str)?.to_string();
                    let name = item
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or(&option_id)
                        .to_string();
                    // Never assume an omitted `kind` is `allow_once`: auto-approval only picks
                    // options explicitly marked `allow_once`.
                    let kind = item
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    Some(AcpPermissionOption {
                        option_id,
                        name,
                        kind,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    PendingPermission {
        rpc_id,
        tool_name,
        summary,
        tool_use_id,
        reason: allow_always_security_warning(params),
        is_question,
        options,
        custom_prompt_override: None,
    }
}

/// Antigravity attaches a security warning to the `allow_always` option of shell and web tool
/// requests (`_meta["agy.security.warning"]`, `{title, message}`): what always allowing would let
/// the agent do. The card shows it, so a user who picks Allow always has read it.
fn allow_always_security_warning(params: &Value) -> Option<String> {
    const LIMIT: usize = 512;
    let warning = params
        .get("options")
        .and_then(Value::as_array)?
        .iter()
        .filter(|item| item.get("kind").and_then(Value::as_str) == Some("allow_always"))
        .find_map(|item| item.pointer("/_meta/agy.security.warning"))?;
    let text = ["message", "title"]
        .iter()
        .filter_map(|key| warning.get(*key).and_then(Value::as_str))
        .map(str::trim)
        .find(|t| !t.is_empty())?;
    // One run of text: line breaks in the agent's words must not stretch the card and push the
    // command or its buttons out of view.
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.chars().count() > LIMIT {
        let cut: String = text.chars().take(LIMIT - 3).collect();
        Some(format!("{cut}..."))
    } else {
        Some(text)
    }
}

pub(super) fn cancel_all_pending_permissions(transport: &AcpTransport, state: &Mutex<HostState>) {
    let drained: Vec<HostPendingPermission> = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.pending_permissions.drain(..).collect()
    };
    for entry in drained {
        let cancel_body = entry.cancel_response();
        let _ = transport.respond_to_agent(entry.perm.rpc_id, cancel_body);
    }
}
