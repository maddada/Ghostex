//! Permission rule mapping, interactive approval/form handling, and live approval level updates.

use std::collections::VecDeque;
use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use super::super::approval::{
    evaluate_permission, AcpApprovalLevel, AcpPermissionOption, PermissionDecision,
};
use super::super::host::PendingPermission;
use super::http::{readable_provider_error_message, OpenCodeHttp};
use super::state::{OpenCodeActivityReporter, OpenCodeState};
use super::{DISMISSED_FORM_MESSAGE, HTTP_TIMEOUT};
use crate::session_chat_opencode::{asks_nothing, form_reply, FormReply};

#[derive(Clone, Debug)]
pub(super) enum PendingOpenCodeKind {
    Permission {
        action: String,
        resources: Vec<String>,
    },
    Form {
        form: Value,
    },
}

#[derive(Clone, Debug)]
pub(super) struct PendingOpenCodeRequest {
    pub(super) request_id: String,
    pub(super) session_id: String,
    pub(super) is_subagent: bool,
    /// The folder a form of no session belongs to (`GLOBAL_SESSION`).
    pub(super) directory: Option<String>,
    pub(super) tool_name: String,
    pub(super) summary: String,
    pub(super) reason: Option<String>,
    pub(super) kind: PendingOpenCodeKind,
}

impl PendingOpenCodeRequest {
    pub(super) fn is_question(&self) -> bool {
        matches!(self.kind, PendingOpenCodeKind::Form { .. })
    }

    pub(super) fn to_ghostex_prompt(&self) -> Value {
        match &self.kind {
            PendingOpenCodeKind::Permission { .. } => {
                let mut prompt = json!({
                    "kind": "approval",
                    "tool": self.tool_name,
                    "summary": self.summary,
                    "toolUseId": self.request_id,
                    "options": [
                        { "optionId": "once", "label": "Allow", "kind": "allow_once" },
                        { "optionId": "reject", "label": "Deny", "kind": "reject_once" }
                    ],
                });
                if let Some(reason) = self.reason.as_deref().filter(|s| !s.trim().is_empty()) {
                    prompt["reason"] = json!(reason);
                }
                prompt
            }
            PendingOpenCodeKind::Form { form } => {
                if let Some(prompt) = crate::session_chat_opencode::form_prompt(form) {
                    if let Ok(val) = serde_json::to_value(prompt) {
                        return val;
                    }
                }
                json!({
                    "kind": "question",
                    "toolUseId": self.request_id,
                    "questions": [],
                })
            }
        }
    }

    pub(super) fn to_activity_permission(&self) -> PendingPermission {
        let prompt = self.to_ghostex_prompt();
        PendingPermission {
            rpc_id: Value::String(self.request_id.clone()),
            tool_name: self.tool_name.clone(),
            summary: self.summary.clone(),
            tool_use_id: Some(self.request_id.clone()),
            reason: self.reason.clone(),
            is_question: self.is_question(),
            options: vec![
                AcpPermissionOption {
                    option_id: "once".to_string(),
                    name: "Allow".to_string(),
                    kind: "allow_once".to_string(),
                },
                AcpPermissionOption {
                    option_id: "reject".to_string(),
                    name: "Deny".to_string(),
                    kind: "reject_once".to_string(),
                },
            ],
            custom_prompt_override: Some(prompt),
        }
    }
}

/// Extract the allowed plan-file edit paths from OpenCode's `GET /api/agent` response for `"plan"`.
pub(super) fn extract_plan_agent_paths(agents_resp: &Value) -> Vec<String> {
    let Some(agents) = agents_resp.get("data").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for agent in agents {
        let id = agent
            .get("id")
            .or_else(|| agent.get("name"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !id.eq_ignore_ascii_case("plan") {
            continue;
        }
        for rule in agent
            .get("permissions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if rule.get("action").and_then(Value::as_str) == Some("edit")
                && rule.get("effect").and_then(Value::as_str) == Some("allow")
            {
                if let Some(res) = rule.get("resource").and_then(Value::as_str) {
                    if !res.is_empty() && res != "*" && !paths.iter().any(|p| p == res) {
                        paths.push(res.to_string());
                    }
                }
            }
        }
    }
    paths
}

/// Build OpenCode 2 session permission rules (last match wins) for Ghostex's approval level,
/// optional `--read-only` mode, and in-memory session-scoped grants.
pub(super) fn build_session_rules(
    level: Option<AcpApprovalLevel>,
    read_only: bool,
    plan_paths: &[String],
    grants: &[(String, String)],
) -> Vec<Value> {
    let mut rules = Vec::new();
    if read_only {
        rules.push(json!({ "action": "shell", "resource": "*", "effect": "ask" }));
        rules.push(json!({ "action": "external_directory", "resource": "*", "effect": "ask" }));
        for (action, resource) in grants {
            if action != "edit" {
                rules.push(json!({ "action": action, "resource": resource, "effect": "allow" }));
            }
        }
        rules.push(json!({ "action": "edit", "resource": "*", "effect": "deny" }));
        for path in plan_paths {
            rules.push(json!({ "action": "edit", "resource": path, "effect": "allow" }));
        }
        return rules;
    }
    let Some(level) = level else {
        for (action, resource) in grants {
            rules.push(json!({ "action": action, "resource": resource, "effect": "allow" }));
        }
        return rules;
    };
    match level {
        AcpApprovalLevel::FullAccess => {
            rules.push(json!({ "action": "*", "resource": "*", "effect": "allow" }));
        }
        AcpApprovalLevel::AutoEdits => {
            rules.push(json!({ "action": "shell", "resource": "*", "effect": "ask" }));
            rules.push(json!({ "action": "edit", "resource": "*", "effect": "allow" }));
            rules.push(json!({ "action": "external_directory", "resource": "*", "effect": "ask" }));
            for (action, resource) in grants {
                rules.push(json!({ "action": action, "resource": resource, "effect": "allow" }));
            }
        }
        AcpApprovalLevel::Ask | AcpApprovalLevel::Auto => {
            rules.push(json!({ "action": "shell", "resource": "*", "effect": "ask" }));
            rules.push(json!({ "action": "edit", "resource": "*", "effect": "ask" }));
            rules.push(json!({ "action": "external_directory", "resource": "*", "effect": "ask" }));
            for (action, resource) in grants {
                rules.push(json!({ "action": action, "resource": resource, "effect": "allow" }));
            }
        }
    }
    rules
}

pub(super) fn opencode_permission_tool_name(action: &str) -> String {
    match action.trim().to_ascii_lowercase().as_str() {
        "shell" | "bash" => "Bash".to_string(),
        "edit" | "write" | "apply_patch" => "Edit".to_string(),
        "read" => "Read".to_string(),
        "external_directory" => "External Directory".to_string(),
        "webfetch" | "websearch" => "Web".to_string(),
        other if !other.is_empty() => action.to_string(),
        _ => "OpenCode".to_string(),
    }
}

fn synthetic_acp_permission_params(action: &str, resources: &[String]) -> Value {
    let lower = action.trim().to_ascii_lowercase();
    let (kind, raw_input, locations) = match lower.as_str() {
        "edit" | "write" | "apply_patch" => {
            let locs: Vec<Value> = resources
                .iter()
                .map(|r| r.trim())
                .filter(|r| !r.is_empty() && *r != "*")
                .map(|r| json!({ "path": r }))
                .collect();
            ("edit", json!({ "resources": resources }), locs)
        }
        "read" => {
            let locs: Vec<Value> = resources
                .iter()
                .map(|r| r.trim())
                .filter(|r| !r.is_empty() && *r != "*")
                .map(|r| json!({ "path": r }))
                .collect();
            // Do not auto-approve `*.env` secret reads in Ask/AutoEdits.
            let is_secret = resources
                .iter()
                .any(|r| r.to_ascii_lowercase().contains(".env"));
            (
                if is_secret { "other" } else { "read" },
                json!({ "resources": resources }),
                locs,
            )
        }
        "shell" | "bash" => (
            "execute",
            json!({ "command": resources.join(" ") }),
            Vec::new(),
        ),
        "external_directory" => ("other", json!({ "resources": resources }), Vec::new()),
        "webfetch" | "websearch" => ("fetch", json!({ "resources": resources }), Vec::new()),
        _ => ("other", json!({ "resources": resources }), Vec::new()),
    };
    json!({
        "toolCall": {
            "name": opencode_permission_tool_name(action),
            "kind": kind,
            "rawInput": raw_input,
            "locations": locations,
        }
    })
}

/// Sends a form's reply, or cancels it. `Err` says why, and whether the form still waits for one.
pub(super) fn send_form_reply(
    http: &OpenCodeHttp,
    req: &PendingOpenCodeRequest,
    reply: FormReply,
    timeout: Duration,
) -> Result<(), (String, bool)> {
    let form = format!("/api/session/{}/form/{}", req.session_id, req.request_id);
    let (method, path, body) = match reply {
        FormReply::Answer(body) => ("POST", format!("{form}/reply"), Some(body)),
        FormReply::Cancel => (
            "DELETE",
            form,
            // A subagent goes on without the answer, told why.
            req.is_subagent
                .then(|| json!({ "message": DISMISSED_FORM_MESSAGE })),
        ),
    };
    let directory = req.directory.as_deref();
    match http.request_raw(method, &path, directory, body.as_ref(), timeout) {
        Ok((status, _)) if (200..300).contains(&status) => Ok(()),
        Ok((404 | 409, _)) => Err((
            "OpenCode isn't waiting for this answer any more.".to_string(),
            false,
        )),
        Ok((status, body)) => {
            let (_, message) = readable_provider_error_message(&body);
            Err((
                if message.is_empty() {
                    format!("OpenCode didn't take the answer (HTTP {status}).")
                } else {
                    message
                },
                true,
            ))
        }
        Err(message) => Err((message, true)),
    }
}

pub(super) fn handle_incoming_permission(
    http: &OpenCodeHttp,
    state: &Arc<Mutex<OpenCodeState>>,
    activity: &OpenCodeActivityReporter,
    perm: &Value,
    target_session_id: &str,
    is_subagent: bool,
) {
    let Some(req_id) = perm
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| crate::session_chat_opencode::safe_id(id))
    else {
        return;
    };
    let action = perm
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("permission")
        .to_string();
    let resources: Vec<String> = perm
        .get("resources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let summary = if resources.is_empty() {
        action.clone()
    } else {
        resources.join("\n")
    };
    let tool_name = opencode_permission_tool_name(&action);
    let (level, roots, cwd, already_pending) = {
        let s = state.lock().unwrap_or_else(|p| p.into_inner());
        let dup = s
            .pending_requests
            .iter()
            .any(|p| p.request_id == req_id && !p.is_question());
        (
            s.approval_level,
            s.writable_roots.clone(),
            s.cwd.clone(),
            dup,
        )
    };
    if already_pending {
        return;
    }

    let allow_opts = vec![
        AcpPermissionOption {
            option_id: "once".to_string(),
            name: "Allow".to_string(),
            kind: "allow_once".to_string(),
        },
        AcpPermissionOption {
            option_id: "reject".to_string(),
            name: "Deny".to_string(),
            kind: "reject_once".to_string(),
        },
    ];
    let synthetic = synthetic_acp_permission_params(&action, &resources);
    let reason = match evaluate_permission(level, &synthetic, &allow_opts, &roots, &cwd) {
        PermissionDecision::AutoApprove { .. } => {
            println!(
                "\r\n[OpenCode Native] Auto-approved ({}): {} ({})",
                level.label(),
                tool_name,
                summary
            );
            let _ = std::io::stdout().flush();
            let _ = http.session(
                target_session_id,
                &format!("/permission/{req_id}/reply"),
                "POST",
                Some(&json!({ "decision": "once" })),
                HTTP_TIMEOUT,
            );
            return;
        }
        PermissionDecision::AskUser { reason } => reason,
    };

    let pending = PendingOpenCodeRequest {
        request_id: req_id.to_string(),
        session_id: target_session_id.to_string(),
        is_subagent,
        tool_name,
        summary,
        reason,
        directory: None,
        kind: PendingOpenCodeKind::Permission { action, resources },
    };
    let was_empty = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let empty = s.pending_requests.is_empty();
        s.pending_requests.push_back(pending);
        empty
    };
    if was_empty {
        activity.sync();
    }
}

/// `directory` is the folder a form of [`GLOBAL_SESSION`] belongs to, which its reply names.
pub(super) fn handle_incoming_form(
    http: &OpenCodeHttp,
    state: &Arc<Mutex<OpenCodeState>>,
    activity: &OpenCodeActivityReporter,
    form: &Value,
    target_session_id: &str,
    directory: Option<&str>,
    is_subagent: bool,
) {
    let Some(form_id) = form
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| crate::session_chat_opencode::safe_id(id))
    else {
        return;
    };
    let summary = form
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Question")
        .to_string();
    let pending = PendingOpenCodeRequest {
        request_id: form_id.to_string(),
        session_id: target_session_id.to_string(),
        is_subagent,
        tool_name: "AskUserQuestion".to_string(),
        summary,
        reason: None,
        directory: directory.map(str::to_string),
        kind: PendingOpenCodeKind::Form { form: form.clone() },
    };
    // Only hidden fields: there is nothing to ask, so it goes out with their defaults.
    if asks_nothing(form) {
        if let Ok(reply) = form_reply(form, &[]) {
            let _ = send_form_reply(http, &pending, reply, HTTP_TIMEOUT);
        }
        return;
    }
    let was_empty = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        if s.pending_requests.iter().any(|p| p.request_id == form_id) {
            return;
        }
        let empty = s.pending_requests.is_empty();
        s.pending_requests.push_back(pending);
        empty
    };
    if was_empty {
        activity.sync();
    }
}

pub(super) fn cancel_all_pending(http: &OpenCodeHttp, state: &Arc<Mutex<OpenCodeState>>) {
    let drained: Vec<PendingOpenCodeRequest> = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        s.pending_requests.drain(..).collect()
    };
    for req in drained {
        match req.kind {
            PendingOpenCodeKind::Permission { .. } => {
                let _ = http.session(
                    &req.session_id,
                    &format!("/permission/{}/reply", req.request_id),
                    "POST",
                    Some(&json!({ "decision": "reject" })),
                    Duration::from_secs(5),
                );
            }
            PendingOpenCodeKind::Form { .. } => {
                let _ = send_form_reply(http, &req, FormReply::Cancel, Duration::from_secs(5));
            }
        }
    }
}

/// Takes the waiting requests a raise to Skip permissions lets through: every permission, never a
/// question, and none while `keep_waiting`.
fn let_through(
    waiting: &mut VecDeque<PendingOpenCodeRequest>,
    keep_waiting: bool,
) -> Vec<PendingOpenCodeRequest> {
    if keep_waiting {
        return Vec::new();
    }
    let (questions, permissions): (Vec<_>, Vec<_>) = std::mem::take(waiting)
        .into_iter()
        .partition(PendingOpenCodeRequest::is_question);
    waiting.extend(questions);
    permissions
}

pub(super) fn apply_approval_level(
    http: &OpenCodeHttp,
    state: &Arc<Mutex<OpenCodeState>>,
    activity: &OpenCodeActivityReporter,
    desired: AcpApprovalLevel,
    keep_waiting: bool,
) -> Result<(), String> {
    let (sid, rules, leave_plan) = {
        let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
        let was_read_only = s.read_only;
        s.approval_level = desired;
        s.cli_default = false;
        if desired != AcpApprovalLevel::Ask {
            s.read_only = false;
        }
        let leave_plan = was_read_only && !s.read_only && s.current_agent == "plan";
        let rules = build_session_rules(
            s.enforced_level(),
            s.read_only,
            &s.plan_agent_paths,
            &s.session_grants,
        );
        (s.session_id.clone(), rules, leave_plan)
    };
    let Some(sid) = sid else {
        return Err("OpenCode session is not initialized.".to_string());
    };
    http.session(
        &sid,
        "",
        "PATCH",
        Some(&json!({ "permissions": rules })),
        HTTP_TIMEOUT,
    )?;
    if leave_plan {
        let _ = http.session(
            &sid,
            "/agent",
            "POST",
            Some(&json!({ "agent": "build" })),
            HTTP_TIMEOUT,
        );
        state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .current_agent = "build".to_string();
    }
    // If raising to FullAccess while permissions are already waiting, auto-approve them now, unless
    // the user raised it from one request's card, which allowed only that one.
    if desired == AcpApprovalLevel::FullAccess {
        let to_auto = {
            let mut s = state.lock().unwrap_or_else(|p| p.into_inner());
            let_through(&mut s.pending_requests, keep_waiting)
        };
        for req in to_auto {
            let _ = http.session(
                &req.session_id,
                &format!("/permission/{}/reply", req.request_id),
                "POST",
                Some(&json!({ "decision": "once" })),
                HTTP_TIMEOUT,
            );
        }
    }
    activity.sync();
    Ok(())
}

#[cfg(test)]
mod keep_waiting_tests {
    use super::*;

    fn permission(id: &str) -> PendingOpenCodeRequest {
        PendingOpenCodeRequest {
            request_id: id.to_string(),
            session_id: "s".to_string(),
            is_subagent: false,
            directory: None,
            tool_name: "bash".to_string(),
            summary: "git push".to_string(),
            reason: None,
            kind: PendingOpenCodeKind::Permission {
                action: "bash".to_string(),
                resources: Vec::new(),
            },
        }
    }

    fn form(id: &str) -> PendingOpenCodeRequest {
        PendingOpenCodeRequest {
            kind: PendingOpenCodeKind::Form { form: json!({}) },
            ..permission(id)
        }
    }

    #[test]
    fn a_raise_from_one_card_lets_no_other_request_through() {
        let mut waiting = VecDeque::from([permission("a"), form("q"), permission("b")]);
        assert!(let_through(&mut waiting, true).is_empty());
        assert_eq!(waiting.len(), 3);
        let through = let_through(&mut waiting, false);
        let ids: Vec<_> = through.iter().map(|req| req.request_id.as_str()).collect();
        assert_eq!(ids, ["a", "b"]);
        assert_eq!(waiting.len(), 1);
        assert!(waiting[0].is_question());
    }
}
