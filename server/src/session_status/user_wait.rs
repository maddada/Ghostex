use super::*;

/// The wait mark (`waitsOnUser`) `next` carries: the agent said it needs the user, and nothing it
/// reported since says the wait is over.
///
/// CDXC:SessionStatus 2026-12-24 WHY:
/// `attention` alone does not say whether a turn finished or the agent waits: Mastra's finished turn, a turn read as over from its title and a bell all enter it without the turn-complete source. Most waits also leave an approval or question card, but Rovo Dev's `on_tool_permission`, Hermes' `pre_approval_request`, a permission Notification and a program's `blocked` leave none, and looking at the session acknowledges their attention to idle. The mark records the reason at the moment it is reported and outlives that acknowledgement; the agent's next report, its own title, an Escape or a new launch ends it. Rovo Dev reports nothing when the user answers, so its mark stays until the turn ends.
/// SEE-ALSO: `session_waits_on_user` in server/src/session_approval.rs (its reader).
pub(super) fn next_waits_on_user(
    previous: &ActivityState,
    next: &ActivityState,
    params: &Map<String, Value>,
    event: Option<&str>,
    event_name: Option<&str>,
) -> Option<bool> {
    if next.activity == "working"
        || next.attention_source.as_deref() == Some(TURN_COMPLETE_ATTENTION_SOURCE)
    {
        return None;
    }
    match event {
        Some("acknowledge" | "markUnread" | "clearInterrupt") => return previous.waits_on_user,
        Some("launch" | "resume" | "agentDetected" | "wake" | "escape" | "terminalExited") => {
            return None
        }
        _ => {}
    }
    let reported =
        read_text(params, "programStatusActivity").or_else(|| read_text(params, "activity"));
    if let Some(reported) = reported {
        let waits = reported == "attention"
            && next.activity == "attention"
            && (params.contains_key("programStatusActivity")
                || asks_the_user(event_name)
                || run_suspended(params, event_name));
        return waits.then_some(true);
    }
    let title = read_text(params, "title");
    let agent = read_text(params, "agentName").or_else(|| next.agent_name.clone());
    match classify_terminal_title_status(title.as_deref(), agent.as_deref()) {
        // Antigravity's bell title is noise (CDXC:SessionStatus 2026-11-22 in transition.rs).
        Some(signal) if signal.agent_name == "antigravity" => previous.waits_on_user,
        Some(signal) if signal.state == "attention" => {
            (next.activity == "attention" || previous.waits_on_user == Some(true)).then_some(true)
        }
        Some(_) => None,
        None => previous.waits_on_user,
    }
}

/// The hook events that enter attention because the agent asks for something. A question tool's
/// own pre-tool event is one too: no other pre-tool event enters attention.
fn asks_the_user(event_name: Option<&str>) -> bool {
    let compact = event_name
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .replace(['_', '-', '.'], "");
    matches!(
        compact.as_str(),
        "askuserquestion"
            | "notification"
            | "ontoolpermission"
            | "permissionrequest"
            | "permissionupdated"
            | "preapprovalrequest"
            | "pretoolcall"
            | "pretooluse"
    )
}

/// Mastra ends a run it suspended for the user's answer with the event of a finished one.
fn run_suspended(params: &Map<String, Value>, event_name: Option<&str>) -> bool {
    event_name.is_some_and(|event| event.trim().eq_ignore_ascii_case("agentend"))
        && read_text(params, "stop_reason").as_deref() == Some("suspended")
}

/// Whether the stored activity carries the wait mark.
pub fn activity_waits_on_user(value: Option<&Value>) -> bool {
    value
        .and_then(|activity| activity.get("waitsOnUser"))
        .and_then(Value::as_bool)
        == Some(true)
}
