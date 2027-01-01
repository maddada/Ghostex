//! Turns that run a command instead of a model reply (`/compact`, `/clear`, `/context`), which end
//! without telling anyone.
//!
//! CDXC:Notifications 2026-12-05 DECISION:
//! User: "i sent a /compact then when it finished the thread gave me an attention (done) notification, let's not do this please". A `/compact`, manual or automatic, never raises the finished notice: the chat goes back to idle quietly, as it was before. A real turn that ends still notifies. The same holds for `/clear` and every other command that runs no model turn.
//! WHY: a Native chat's hooks are dropped (agent_hooks/nested_agent.rs), so its host reports every turn end as `Stop`, which reads as a finished reply. Two signals cover it. gxserver marks the turn a Native `/compact` or `/clear` send starts, the way it marks its own idle compaction (agents/idle_compaction.rs); that covers every Native agent, hosts started before an update included, and keeps an unread reply unread. The Claude host also says when a command's turn ran no model reply (`noModelTurn`, from `num_turns: 0` on the turn's result), which covers `/context`, `/usage` and the rest without a list of names. A Terminal-based Claude chat's turns end through Claude Code's program-status reports, where program_status/command_turn.rs reads the transcript and adds the same `noModelTurn`.
//! SEE-ALSO: server/src/acp/channel.rs `send`, server/src/acp/driver_claude/ (the `result` arm), server/src/acp/host/endpoint.rs `report_activity_with_error`, server/src/program_status/command_turn.rs.

use serde_json::{Map, Value};

use crate::paths::GxserverPaths;
use crate::session_chat_send::SessionChatSendTarget;

/// The turn end param a Native host, or the program-status intake, adds when a turn ran no model reply.
pub(crate) const NO_MODEL_TURN_PARAM: &str = "noModelTurn";

/// Whether a chat send of `text` to a Native `family` agent compacts or clears its conversation.
fn is_context_command(family: &str, text: &str) -> bool {
    match text.split_whitespace().next() {
        Some("/compact") => true,
        Some("/summarize") => family == "cursor",
        Some("/clear") => matches!(family, "claude" | "codex"),
        _ => false,
    }
}

/// Called before a message goes to a Native host: marks the turn a compact or clear command will
/// start, and drops a mark an earlier command left when the message starts a turn of its own.
/// Returns whether this send wrote the mark.
pub(crate) fn mark_native_send(
    paths: &GxserverPaths,
    target: &SessionChatSendTarget,
    text: &str,
    interrupt: bool,
) -> bool {
    let (project_id, session_id) = (&target.project_id, &target.session_id);
    // A message folded into a running turn starts none of its own, so that turn still notifies.
    let folds_into_running_turn = !interrupt
        && crate::acp::channel::channel_state(project_id, session_id)
            .is_some_and(|state| state.get("working").and_then(Value::as_bool) == Some(true));
    if folds_into_running_turn {
        return false;
    }
    let quiet = crate::acp::resolve_native_family_for_session(&target.session)
        .is_some_and(|family| is_context_command(&family, text));
    let mark = quiet
        .then(|| super::idle_compaction::turn_mark(&target.session, &crate::domain::now_iso()));
    super::idle_compaction::write_turn_mark(paths, project_id, session_id, mark.as_ref());
    quiet
}

/// Takes the mark off again: the command did not start a turn of its own.
pub(crate) fn unmark_native_send(paths: &GxserverPaths, target: &SessionChatSendTarget) {
    super::idle_compaction::write_turn_mark(paths, &target.project_id, &target.session_id, None);
}

/// Stores a turn end the host says ran no model reply as already seen: no dot, Notifications row,
/// sound or push. Returns whether `update` was one.
pub(crate) fn quiet_no_model_turn_end(
    params: &Map<String, Value>,
    update: &mut crate::session_status::ActivityUpdate,
) -> bool {
    if params.get(NO_MODEL_TURN_PARAM).and_then(Value::as_bool) != Some(true)
        || !crate::session_status::update_enters_turn_complete_attention(update)
    {
        return false;
    }
    crate::session_status::settle_entered_turn_end_as_seen(update);
    true
}
