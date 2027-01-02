//! The level to return to after an approved exit from a read-only Claude thread.

use super::*;
use crate::acp::approval::{resolve_explicit_starting_level_in, AcpApprovalLevel};
use crate::security::Principal;
use crate::session_chat::SessionChatInteractivePrompt;
use ghostex_settings_catalog::permission_level::{self, PermissionLevel};

/// Only an answer from the user's app or Ghostex itself, bound to the actual
/// plan request, can restore the user's level. No field in the answer can request it.
pub(crate) fn authorized(
    caller: Option<&Principal>,
    front: Option<&SessionChatInteractivePrompt>,
    named: Option<&str>,
    decision: &str,
) -> bool {
    matches!(
        caller,
        None | Some(Principal::Owner { .. } | Principal::Device { .. })
    ) && matches!(decision, "1" | "allow" | "allow_once")
        && matches!(front, Some(SessionChatInteractivePrompt::Approval {
            tool, tool_use_id: Some(id), ..
        }) if tool == "ExitPlanMode" && !id.is_empty() && named == Some(id.as_str()))
}

/// CDXC:Permissions 2027-01-02 DECISION:
/// User: "Its fine for claude to leave plan mode when i have skip permissions enabled and then it can run commands as it needs!" The Ask forced at launch protects the plan. Keeping it after approval sent ordinary commands to Autopilot until its hourly limit left them all for the user. Restore Skip for this run only, using the current confirmed level and respecting narrower overrides.
fn follows_skip(session: &Value, project: &Value, settings: &Map<String, Value>) -> bool {
    let Some(runtime) = session.get("runtimeSettings").and_then(Value::as_object) else {
        return false;
    };
    if !crate::coordinators::is_read_only_thread(Some(runtime))
        || crate::acp::session_acp_family(session).as_deref() != Some("claude")
        || crate::agents::is_gbot_chat(Some(runtime))
        || crate::agents::is_gbot_api_chat(Some(runtime))
        || crate::side_chats::parent_of(session).is_some()
        || !permission_level::skip_confirmed(settings)
        || crate::agents::permission_level::launch_level(settings, project)
            != PermissionLevel::SkipPermissions
    {
        return false;
    }
    let Some(agent_id) = session.get("agentId").and_then(Value::as_str) else {
        return false;
    };
    let launch = session.get("launchSettings").and_then(Value::as_object);
    let agent = crate::agents::resolve_project_agent_config(project, agent_id, launch);
    resolve_explicit_starting_level_in(
        "claude",
        runtime,
        &agent,
        launch.unwrap_or(&Map::new()),
        settings,
        Some(project),
    ) == Some(AcpApprovalLevel::FullAccess)
}

/// Called under the same lock as a change from the chat's Mode menu.
pub(crate) fn restore(state: &AppState, project_id: &str, session_id: &str) -> Option<bool> {
    let db = open_gxserver_database(&state.paths).ok()?;
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let session = repo.get_session(project_id, session_id).ok()??;
    if !crate::coordinators::is_worker_session(&db, &session) {
        return None;
    }
    let project = repo.get_project(project_id).ok()??;
    let project = crate::agents::project_with_global_agent_list(&db, &project).unwrap_or(project);
    let settings = crate::shared_settings_file::read_shared_settings(&state.paths)?;
    Some(follows_skip(&session, &project, settings.as_object()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_trusted_answers_to_the_named_plan_can_restore_skip() {
        let front = serde_json::from_value(json!({
            "kind": "approval", "tool": "ExitPlanMode", "toolUseId": "plan1"
        }))
        .unwrap();
        let owner = Principal::Owner {
            device_id: "desktop".into(),
        };
        let agent = Principal::Session {
            project_id: "P1".into(),
            session_id: "G1".into(),
            role: crate::security::SessionRole::Thread,
        };
        let prompt = Some(&front);
        assert!(authorized(None, prompt, Some("plan1"), "1"));
        assert!(authorized(Some(&owner), prompt, Some("plan1"), "allow"));
        for caller in [agent, Principal::LocalAgent, Principal::Anonymous] {
            assert!(!authorized(Some(&caller), prompt, Some("plan1"), "allow"));
        }
        assert!(!authorized(None, prompt, None, "1"));
        assert!(!authorized(None, prompt, Some("old"), "1"));
        assert!(!authorized(None, prompt, Some("plan1"), "deny"));
        assert!(!authorized(None, None, Some("plan1"), "1"));
        let other = serde_json::from_value(json!({
            "kind": "approval", "tool": "Bash", "toolUseId": "plan1"
        }))
        .unwrap();
        assert!(!authorized(None, Some(&other), Some("plan1"), "1"));
    }

    #[test]
    fn forced_ask_does_not_mask_confirmed_skip_but_stricter_choices_win() {
        let project = json!({"projectId":"P1"});
        let session = json!({"agentId":"claude","runtimeSettings":{
            "nonCliMode":true, "acpFamily":"claude", "readOnlyThread":true, "acpApprovalLevel":"ask"
        }});
        let mut settings = json!({"agentPermissionLevel":"skip-permissions",
            "agentPermissionLevelConfirmedAt":"2027-01-02T00:00:00Z"})
        .as_object()
        .unwrap()
        .clone();
        assert!(follows_skip(&session, &project, &settings));
        for (key, value) in [
            ("acpApprovalLevelPicked", json!(true)),
            ("acpApprovalLevelKept", json!(true)),
            ("acpFamily", json!("codex")),
            ("readOnlyThread", json!(false)),
            ("gbot", json!({"botId":"b1"})),
        ] {
            let mut changed = session.clone();
            changed["runtimeSettings"][key] = value;
            assert!(!follows_skip(&changed, &project, &settings), "{key}");
        }
        let mut narrower = session.clone();
        narrower["launchSettings"] = json!({"acceptAllMode":"disabled"});
        assert!(!follows_skip(&narrower, &project, &settings));
        settings.insert(
            "agentPermissionLevelProjects".into(),
            json!({"P1":"ask-everything"}),
        );
        assert!(!follows_skip(&session, &project, &settings));
        settings.remove("agentPermissionLevelProjects");
        settings.remove("agentPermissionLevelConfirmedAt");
        assert!(!follows_skip(&session, &project, &settings));
    }
}
