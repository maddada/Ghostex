//! Skip permissions for Native chats (Never stop for approvals): a Native chat in Full
//! permissions gets each approval card answered with Allow as soon as its host stores it, while
//! the switch is on and confirmed (packages/settings-catalog/src/never_stop.rs); its plan's
//! "Ready to code?" approved while "Switch from plan mode to edit mode" is on; and each delete
//! command handed to the supervisor while "Check delete commands with the supervisor" is on
//! (packages/settings-catalog/src/permission_level.rs, where the user's decision is).
//!
//! CDXC:NativeApprovals 2026-12-05 WHY: the answer goes through the chat's own answer route as gxserver itself (`caller` `None`, as Autopilot's answers do), so it is checked against the request the host waits on first and reaches every Native agent's host the same way. It answers only an approval the host holds while its level is Full permissions: a question and a removal Claude's safety check flagged as dangerous stay with the user. At Full permissions the host refuses removing a whole home, system or project folder before any card exists (acp/claude_flagged.rs), so that refusal stays, and the chat goes on without it. Codex's network asks are approved.
//! CDXC:Permissions 2026-12-06 WHY: the plan exit was left with the user before levels existed; Skip permissions approves it ("switching from plan mode to edit mode ... we just approve those automatically"), through its own switch so a person who had Never stop for approvals before keeps a plan exit waiting until they pick Skip permissions.
//! SEE-ALSO: server/src/server/agent_http.rs (calls [`card_stored`]), server/src/session_chat_send/answer_http.rs (the answer route), server/src/settings_agent_writable.rs (who may turn it on), server/src/server/delete_check.rs (the delete check).

use serde_json::{json, Map, Value};

use super::AppState;

/// This computer's settings.
fn settings(state: &AppState) -> Map<String, Value> {
    crate::session_lifecycle::read_sidebar_settings(&state.paths)
        .and_then(|settings| settings.as_object().cloned())
        .unwrap_or_default()
}

/// What to do with a Native host's waiting approval.
#[derive(Debug, PartialEq, Eq)]
enum Act {
    /// Allow it: the card's `toolUseId` (`None` when the host gave none).
    Allow(Option<String>),
    /// Hand it to the supervisor's delete check.
    CheckDelete {
        tool: String,
        command: String,
        tool_use_id: String,
    },
    /// Refuse it and tell the agent: it would remove a whole home, system or project folder.
    RefuseWipe(Option<String>),
}

/// What to do with the approval in a Native host's `state` snapshot, or `None` when nothing here
/// answers it for the user. `folder`: the chat's folder.
fn act_on(host: &Value, settings: &Map<String, Value>, folder: &str) -> Option<Act> {
    use ghostex_settings_catalog::{never_stop, permission_level};
    if host.get("approvalLevel").and_then(Value::as_str) != Some("full-access") {
        return None;
    }
    let request = host
        .get("pendingPermission")
        .filter(|request| !request.is_null())?;
    if request.get("kind").and_then(Value::as_str) != Some("approval") {
        return None;
    }
    let tool = request
        .get("tool")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let tool_use_id = request
        .get("toolUseId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string);
    let reason = request.get("reason").and_then(Value::as_str);
    if tool.eq_ignore_ascii_case("ExitPlanMode") || tool.eq_ignore_ascii_case("exit_plan_mode") {
        return permission_level::plan_exit_on(settings).then_some(Act::Allow(tool_use_id));
    }
    let command = request
        .get("summary")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A card held for the delete check (a removal Claude flagged included) goes to the
    // supervisor; any other removal Claude flagged stays with the user.
    let held_for_check = crate::acp::delete_check::is_delete_check_card(reason);
    if !held_for_check && crate::acp::is_claude_flagged_removal(reason) {
        return None;
    }
    let deletes = held_for_check || crate::acp::delete_check::is_delete_command(command);
    if deletes && permission_level::delete_check_on(settings) {
        if crate::acp::delete_check::wipes_whole_folder(command, std::path::Path::new(folder)) {
            return Some(Act::RefuseWipe(tool_use_id));
        }
        // The supervisor's answer names the card, so it needs a plain id; without one the card
        // waits for the user.
        let id = tool_use_id.filter(|id| {
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        })?;
        return Some(Act::CheckDelete {
            tool: tool.to_string(),
            command: command.to_string(),
            tool_use_id: id,
        });
    }
    never_stop::never_stop_on(settings).then_some(Act::Allow(tool_use_id))
}

/// A card was just stored for this session: when it is a Native chat's approval in Full
/// permissions, act on it as the switches say.
pub(crate) fn card_stored(state: &AppState, project_id: &str, session_id: &str) {
    use ghostex_settings_catalog::{never_stop, permission_level};
    let settings = settings(state);
    if !never_stop::never_stop_on(&settings)
        && !permission_level::plan_exit_on(&settings)
        && !permission_level::delete_check_on(&settings)
    {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let state = state.clone();
    let key = (project_id.to_string(), session_id.to_string());
    runtime.spawn(async move {
        let (host, folder) = {
            let (state, key) = (state.clone(), key.clone());
            tokio::task::spawn_blocking(move || {
                let host = crate::acp::channel::channel_state_fresh(&key.0, &key.1);
                // Read after the host's level: the mark is there before the host is on Skip
                // permissions. What waited before a press on a card stays the user's.
                if crate::stop_asking::left_waiting(&state.paths, &key.0, &key.1) {
                    return Default::default();
                }
                (host, super::delete_check::chat_folder(&state, &key))
            })
            .await
            .unwrap_or_default()
        };
        let Some(act) = host
            .as_ref()
            .and_then(|host| act_on(host, &settings, &folder))
        else {
            return;
        };
        let (tool_use_id, decision, told) = match act {
            Act::CheckDelete {
                tool,
                command,
                tool_use_id,
            } => {
                super::delete_check::hand_over(&state, &key, &tool, &command, &tool_use_id);
                return;
            }
            Act::Allow(id) => (id, "allow", None),
            Act::RefuseWipe(id) => (id, "deny", Some(super::delete_check::WIPE_MESSAGE)),
        };
        let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
            &state,
            None,
            "/api/answerSessionChatPrompt".to_string(),
            uuid::Uuid::new_v4().to_string(),
            &json!({ "params": {
                "projectId": key.0,
                "sessionId": key.1,
                "kind": "approval",
                "decision": decision,
                "toolUseId": tool_use_id,
            } }),
        )
        .await;
        let mut result = if routed.response.status().is_success() {
            Ok(())
        } else {
            Err("The chat's request changed before it was answered.".to_string())
        };
        if let (Ok(()), Some(message)) = (&result, told) {
            result =
                super::autopilot_runtime::send_after_prompt_closes(&state, &key, message).await;
        }
        crate::audit::record(
            crate::audit::Action::new(
                "nativeApprovals.neverStop",
                if told.is_some() {
                    "Skip permissions refused a command that would remove a whole folder"
                } else {
                    "Skip permissions answered an approval for an agent"
                },
            )
            .target(format!("{}:{}", key.0, key.1)),
            crate::audit::Actor::Ghostex,
            crate::audit::Outcome::of(&result),
            None,
        );
    });
}
