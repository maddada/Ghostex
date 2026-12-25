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
    // policy (`acp/approval.rs`) and AskUserQuestion / ExitPlanMode always prompt the user, and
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
