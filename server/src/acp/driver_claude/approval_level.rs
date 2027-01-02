//! Permission levels: changing them while Claude runs, and its own ask rules.

use super::*;

/// Map Claude Code's reported native `permissionMode` / `current_permission_mode` to Ghostex's
/// chat mode picker approval level.
pub(super) fn claude_native_mode_to_approval_level(native_mode: &str) -> AcpApprovalLevel {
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

pub(super) fn apply_claude_approval_level(
    transport: &ClaudeTransport,
    state: &Mutex<ClaudeState>,
    mode_sync_lock: &Mutex<()>,
    target_level: AcpApprovalLevel,
    leave_read_only: bool,
) -> Result<(), String> {
    let _mode_guard = mode_sync_lock.lock().unwrap_or_else(|p| p.into_inner());
    // Keep Claude in `"plan"` while a `--read-only` thread stays at `Ask`, in `"default"` for
    // Ask / Auto-edits / Full access so `can_use_tool` always routes through Ghostex's allow-once
    // policy (`acp/approval/`) and AskUserQuestion / ExitPlanMode always prompt the user, and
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
pub(super) fn refresh_claude_ask_rules(transport: &ClaudeTransport, state: &Mutex<ClaudeState>) {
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

/// An older server sends no grant. Never carry a new level over to a request
/// queued while still planning.
pub(super) fn may_restore_skip(
    state: &ClaudeState,
    target_tool_use_id: Option<&str>,
    params: &Value,
) -> bool {
    state.read_only
        && state.approval_level == AcpApprovalLevel::Ask
        && target_tool_use_id.is_some()
        && state.pending_requests.is_empty()
        && params.get("restoreSkipAfterPlan") == Some(&Value::Bool(true))
}

/// Claude can enter Plan again after the original read-only plan ended.
/// A successful second exit at Full keeps the first exit's grant.
pub(super) fn skip_after_plan(
    previously_restored: bool,
    restore: bool,
    level: AcpApprovalLevel,
    applied: bool,
) -> bool {
    applied && level == AcpApprovalLevel::FullAccess && (restore || previously_restored)
}

/// A reconnect can preserve a live grant, never confer one on a fresh host.
pub(super) fn keep_restored_skip(
    restored: bool,
    current: AcpApprovalLevel,
    desired: AcpApprovalLevel,
    reply: &Value,
) -> bool {
    restored
        && current == AcpApprovalLevel::FullAccess
        && desired == AcpApprovalLevel::Ask
        && reply["newlyRegistered"] == true
        && reply["keepRestoredSkip"] == true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_exit_needs_one_named_request_and_an_active_read_only_plan() {
        let mut state = ClaudeState::new(None, true, PathBuf::from("/"), vec![], None, None);
        let grant = json!({"restoreSkipAfterPlan":true});
        assert!(may_restore_skip(&state, Some("plan"), &grant));
        assert!(!may_restore_skip(&state, None, &grant));
        assert!(!may_restore_skip(&state, Some("plan"), &json!({})));
        state.read_only = false;
        assert!(!may_restore_skip(&state, Some("plan"), &grant));
        state.read_only = true;
        state.pending_requests.push_back(PendingClaudeRequest {
            request_id: "req2".into(),
            tool_name: "Bash".into(),
            summary: "pwd".into(),
            tool_use_id: Some("second".into()),
            raw_input: json!({}),
            reason: None,
            is_question: false,
            elicitation: None,
        });
        assert!(!may_restore_skip(&state, Some("plan"), &grant));
    }

    #[test]
    fn second_plan_exit_keeps_the_first_grant_for_reconnect() {
        use AcpApprovalLevel::{Ask, FullAccess};
        let first = skip_after_plan(false, true, FullAccess, true);
        let second = skip_after_plan(first, false, FullAccess, true);
        let reply = json!({"newlyRegistered":true, "keepRestoredSkip":true});
        assert!(keep_restored_skip(second, FullAccess, Ask, &reply));
        assert!(!skip_after_plan(first, false, Ask, true));
        assert!(!skip_after_plan(first, false, FullAccess, false));
        assert!(!skip_after_plan(false, false, FullAccess, true));
    }

    #[test]
    fn reconnect_preserves_only_a_live_skip_with_fresh_confirmation() {
        use AcpApprovalLevel::{Ask, FullAccess};
        let reply = json!({"newlyRegistered":true, "keepRestoredSkip":true});
        assert!(keep_restored_skip(true, FullAccess, Ask, &reply));
        assert!(!keep_restored_skip(false, FullAccess, Ask, &reply));
        assert!(!keep_restored_skip(true, Ask, Ask, &reply));
        assert!(!keep_restored_skip(
            true,
            FullAccess,
            Ask,
            &json!({"newlyRegistered":true})
        ));
        assert!(!keep_restored_skip(
            true,
            FullAccess,
            Ask,
            &json!({"keepRestoredSkip":true})
        ));
    }
}
