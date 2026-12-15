//! CDXC:Sessions 2026-09-11 DECISION:
//! User: add "Unpark after sending a message" (on by default), which unparks a parked session when the user sends an actual message there.
//! 2026-09-12: the same message also ends a snooze, since a snoozed session the user is talking to again has no reason to stay in the Snoozed section.
//! gxserver owns it because it is the one place that sees prompts from every surface: chat sends from the desktop, web and mobile clients all go through the chat queue runtime, and terminal-typed prompts arrive as agent hook events.
//! Only explicit prompt-submit hook events count as a message. The first user message rides on every later hook event as cached sidecar state, so its presence says nothing about this event, and tool or turn events fire long after the user last typed.
//! Option commands Ghostex types on the user's behalf and raw keys are not messages either.
//! 2026-12-15 (GitHub #1634): for an agent with no prompt-submit hook, a turn start the user makes while using the session also counts (`is_user_turn_start`).
//! SEE-ALSO: server/src/server/agent_http.rs, server/src/session_chat_queue_runtime/post_send.rs, packages/settings-catalog/src/data/defaults.rs.

use std::path::Path;

use serde_json::{json, Map, Value};

use crate::domain::{DomainRepository, DomainStateError, SessionLifecycleFields};
use crate::session_lifecycle::is_snoozed_by_clock;
use crate::session_status::parse_iso_ms;

const SETTING_KEY: &str = "unparkAfterSendingMessage";

/// Absent file, unreadable file, or absent key all mean the shipped default: on.
/// Only an explicit `false` turns the behaviour off.
pub(crate) fn unpark_after_sending_message_enabled(app_config_dir: &Path) -> bool {
    let Some(settings) = crate::shared_settings_file::read_shared_settings_in(app_config_dir)
    else {
        return true;
    };
    settings.get(SETTING_KEY).and_then(Value::as_bool) != Some(false)
}

/// Whether an agent hook event is the user submitting a prompt: Claude's and
/// Mastra's `UserPromptSubmit`, or Cursor's `beforeSubmitPrompt`. Codex has no
/// prompt-submit hook, so a prompt typed into a Codex terminal is not seen here;
/// its chat sends still reach the queue runtime.
pub(crate) fn is_user_prompt_submit_hook_event(params: &Map<String, Value>) -> bool {
    params
        .get("eventName")
        .or_else(|| params.get("rawEventName"))
        .and_then(Value::as_str)
        .map(|event_name| event_name.trim().to_ascii_lowercase())
        .is_some_and(|event_name| {
            matches!(
                event_name.as_str(),
                "userpromptsubmit" | "beforesubmitprompt"
            )
        })
}

/// CDXC:Sessions 2026-12-15 WHY:
/// GitHub #1634: a message typed into the terminal of an agent with no prompt-submit hook
/// (Antigravity, whose turns open with `PreInvocation`, and any agent the hook-free observer
/// follows) never unparked its session, so it stayed Parked while it worked on the message. A
/// hook event that takes the agent from not working to working, while the user is using that
/// session (on screen in a focused Ghostex window, or typed into, `ClientPresence::is_session_in_use`),
/// is the user sending it a message. Mid-turn tool events and a wake the user is not watching do
/// not count: the agent was already working, or nobody is there.
pub(crate) fn is_user_turn_start(hook_result: &Value, session_in_use: bool) -> bool {
    if !session_in_use {
        return false;
    }
    let previous = hook_result
        .get("previousActivity")
        .and_then(Value::as_str)
        .unwrap_or("idle");
    let current = hook_result
        .pointer("/activity/activity")
        .and_then(Value::as_str);
    previous != "working" && current == Some("working")
}

/// Clears `isParked` and any live snooze on a session the user just sent a
/// message to. Returns whether the row changed so the caller publishes a
/// presentation delta. The flags are read before the settings file so the
/// common case, a session that is neither parked nor snoozed, costs no file
/// read.
pub(crate) fn unpark_session_after_user_message(
    repository: &DomainRepository<'_>,
    app_config_dir: &Path,
    project_id: &str,
    session_id: &str,
    now_iso: &str,
) -> Result<bool, DomainStateError> {
    let Some(session) = repository.get_session(project_id, session_id)? else {
        return Ok(false);
    };
    let is_parked = session.get("isParked").and_then(Value::as_bool) == Some(true);
    let lifecycle = SessionLifecycleFields::from_session(&session);
    let is_snoozed = parse_iso_ms(now_iso)
        .map(|now_ms| is_snoozed_by_clock(&lifecycle, now_ms))
        .unwrap_or(false);
    if !is_parked && !is_snoozed {
        return Ok(false);
    }
    if !unpark_after_sending_message_enabled(app_config_dir) {
        return Ok(false);
    }
    if is_parked {
        let mut update = Map::new();
        update.insert("projectId".to_string(), json!(project_id));
        update.insert("sessionId".to_string(), json!(session_id));
        update.insert("isParked".to_string(), Value::Bool(false));
        repository.update_session(&update)?;
    }
    if is_snoozed {
        let mut next = lifecycle.clone();
        next.clear_snooze();
        repository.write_session_lifecycle(project_id, session_id, &next, now_iso)?;
    }
    Ok(true)
}
