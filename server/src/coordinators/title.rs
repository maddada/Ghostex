//! The names a coordinator and its threads keep: the one the user gave a coordinator in the New
//! Coordinator dialog (or `ghostex coordinator create --title`), and the one a coordinator gave a
//! thread with `--title`, stay whatever the agent later calls the conversation.

use rusqlite::Connection;
use serde_json::Value;

use super::records::{read_coordinator, read_thread};
use super::role::{coordinator_role_is_skill, COORDINATOR_SKILL_ONLY_START_SETTING};

/// True for an orchestrator that started with nothing but the skill line (a handoff, whose message
/// waits as a draft, or a `create` with no task): its placeholder "Coordinator" stays, because
/// anything the agent names it from that first message is the skill line.
///
/// CDXC:Coordinators 2026-11-02 DECISION:
/// User: "the skill line must never become a title". A handed-off orchestrator was named "Ghostex orchestrator skill" by its agent, which had only `/ghostex-orchestrator` to go on, instead of keeping the "Coordinator" every orchestrator starts with. It keeps "Coordinator" (like an unnamed `create`, which the agent's first real request names) until the user renames it; this supersedes, for a start without a task, the 2026-10-03 rule that the agent's first name replaces the placeholder. Since 2026-12-12 gxserver names it "<Topic> Coordinator" from the user's first real request (`coordinator_auto_title_eligible` below); the agent's own naming still stays out.
fn is_skill_only_start(session: &Value) -> bool {
    coordinator_role_is_skill(session)
        && session
            .pointer(&format!(
                "/runtimeSettings/{COORDINATOR_SKILL_ONLY_START_SETTING}"
            ))
            .and_then(Value::as_bool)
            == Some(true)
}

/// True when an agent-chosen title (its terminal title, or its own session metadata such as a
/// Codex thread name) must not replace this session's title.
///
/// CDXC:Coordinators 2026-10-03 DECISION:
/// User: "we should keep the name i assigned for the coordinator at the start. no auto renaming for coordinators." Claude's terminal title and Codex's thread name are adopted for every other session, so a coordinator was renamed from its first message. A coordinator therefore ignores the agent's naming; a rename the user asks for (the sidebar's Rename, which types `/rename` and waits for the agent's metadata to confirm it) still applies. A coordinator created without a name is saved as a placeholder "Coordinator", so the agent's first name replaces it once and is then kept like a typed one.
/// CDXC:Coordinators 2026-10-05 DECISION:
/// User chose to have threads keep the title the coordinator gives them with `--title`, like coordinators keep theirs: Claude's or Codex's own auto-title must not replace it. This supersedes the 2026-10-03 rule that threads keep naming themselves. A short brief let Claude name thread G9c61 after its coordinator (the only name in its first message, observed 2026-10-05), and a title that follows the agent also changed whenever a thread's identity briefly pointed at another conversation. The user's own rename of a thread still applies, and a thread started without a title (a placeholder) is named once by its agent and then kept.
pub fn keeps_its_given_title(db: &Connection, session: &Value) -> bool {
    // Autopilot's supervisor keeps "Autopilot supervisor" (server/src/autopilot/supervisor.rs).
    if crate::autopilot::keeps_ghostex_title(session) {
        return true;
    }
    // Ghostex Flow finds its chat by what it is, but the user finds it by its name.
    if crate::flow_agent::is_flow_chat(session) {
        return true;
    }
    let title_source = session
        .pointer("/runtimeSettings/titleSource")
        .and_then(Value::as_str);
    if title_source == Some("placeholder") {
        return is_skill_only_start(session);
    }
    // A chat that changed its agent keeps the name it had: the new agent's own name for it is about
    // its first message there, not the chat (joined_chat/).
    if crate::joined_chat::record::JoinedChat::of_session(session).is_some() {
        return true;
    }
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    let (project_id, session_id) = (text("projectId"), text("sessionId"));
    read_coordinator(db, project_id, session_id)
        .ok()
        .flatten()
        .is_some()
        || read_thread(db, project_id, session_id)
            .ok()
            .flatten()
            .is_some()
}

/// The runtime setting a coordinator's "<Topic> Coordinator" name is recorded under, so it is
/// named once.
pub const COORDINATOR_AUTO_TITLE_APPLIED_KEY: &str = "coordinatorAutoTitleAppliedAt";

/// The word every name [`coordinator_title_from_topic`] makes ends in.
const COORDINATOR_TITLE_SUFFIX: &str = "Coordinator";

/// True when `session` is a coordinator Ghostex still names from its first request: one with no
/// name from the user, nor one it already named.
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User: "we need to auto rename ghostex coordinator threads as soon as we post first message in them ... and i dont mean the auto rename that just says something generic. I think we need to call them 'Xyz Coordinator'". A coordinator started without a name stayed "Coordinator" or "Codex Session", because the agent's own naming is kept away from coordinators (2026-10-03) and the quiet fallback skips them. As soon as its first real request arrives, gxserver names it "<Topic> Coordinator" from that request with the Quick tasks model (`schedule_coordinator_auto_title` in server/src/server/title_generation/coordinator_title.rs), never from the skill line. Supersedes, for that first request, the 2026-11-02 rule above that a coordinator started on the skill line alone keeps "Coordinator" until the user renames it. A name the user gave (the New Coordinator dialog, `create --title`, Rename, Generate Name, `rename-session`) is never replaced, and a coordinator is named this way only once; after that `keeps_its_given_title` keeps the name.
pub fn coordinator_auto_title_eligible(db: &Connection, session: &Value) -> bool {
    let runtime = |key: &str| {
        session
            .pointer(&format!("/runtimeSettings/{key}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    };
    if session
        .pointer(&format!(
            "/runtimeSettings/{COORDINATOR_AUTO_TITLE_APPLIED_KEY}"
        ))
        .is_some_and(|value| !value.is_null())
        || runtime("pendingAgentTitleRequestTitle").is_some()
        || runtime("pendingAgentTitleRequestTitleSource") == Some("user")
        || runtime("gxserverManualTitleGenerationRequestedAt").is_some()
        || runtime("gxserverFirstPromptAutoTitleReason") == Some("manual-generate-name")
    {
        return false;
    }
    // "user" is a typed name; "orchestrator" and "thread" are names coordinators give threads.
    if matches!(
        runtime("titleSource"),
        Some("user" | "orchestrator" | "thread")
    ) {
        return false;
    }
    let text = |key: &str| session.get(key).and_then(Value::as_str).unwrap_or_default();
    read_coordinator(db, text("projectId"), text("sessionId"))
        .ok()
        .flatten()
        .is_some()
}

/// The request a coordinator is named from: the first prompt with something left once the
/// coordinator's skill line is taken out. Messages from other agents (thread reports) never name
/// it.
pub fn coordinator_title_source<'a>(prompts: impl IntoIterator<Item = &'a str>) -> Option<String> {
    prompts.into_iter().find_map(|prompt| {
        if super::brief::split_agent_message(prompt).is_some() {
            return None;
        }
        let request = ghostex_gx_chat_core::transcript::internal_wake::shown_words(prompt)
            .lines()
            .filter(|line| !is_coordinator_skill_line(line))
            .collect::<Vec<_>>()
            .join("\n");
        let request = request.trim();
        (!request.is_empty()).then(|| request.to_string())
    })
}

/// A skill line a coordinator's first message starts with, in any agent's spelling and from
/// before the 2026-11-20 guide line.
fn is_coordinator_skill_line(line: &str) -> bool {
    let line = line.trim();
    line.starts_with("Read and adhere to this skill:")
        || matches!(
            line,
            "/ghostex-orchestrator"
                | "$ghostex-orchestrator"
                | "/ghostex-coordinator"
                | "$ghostex-coordinator"
        )
}

/// "<Topic> Coordinator" from the topic the title model answered. A topic that already ends in
/// "Coordinator" (or "Orchestrator") is not given a second one; an empty topic names nothing.
pub fn coordinator_title_from_topic(topic: &str) -> Option<String> {
    let mut words: Vec<&str> = topic.split_whitespace().collect();
    while words.last().is_some_and(|word| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        word.eq_ignore_ascii_case("coordinator") || word.eq_ignore_ascii_case("orchestrator")
    }) {
        words.pop();
    }
    // Three words keep it scannable in the sidebar; the model is asked for one to three.
    words.truncate(3);
    let topic = words.join(" ");
    let topic = topic.trim_matches(|c: char| !c.is_alphanumeric());
    (!topic.is_empty()).then(|| format!("{topic} {COORDINATOR_TITLE_SUFFIX}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn coordinator(title_source: &str, skill_only_start: bool) -> Value {
        let mut runtime = json!({ "coordinatorRole": "skill", "titleSource": title_source });
        if skill_only_start {
            runtime["coordinatorSkillOnlyStart"] = json!(true);
        }
        json!({ "projectId": "P1", "sessionId": "S1", "title": "Coordinator", "runtimeSettings": runtime })
    }

    #[test]
    fn a_coordinator_that_started_on_the_skill_line_alone_keeps_its_placeholder() {
        let db = Connection::open_in_memory().unwrap();
        assert!(keeps_its_given_title(
            &db,
            &coordinator("placeholder", true)
        ));
    }

    #[test]
    fn a_coordinator_whose_first_message_had_a_request_may_be_named_from_it() {
        let db = Connection::open_in_memory().unwrap();
        assert!(!keeps_its_given_title(
            &db,
            &coordinator("placeholder", false)
        ));
    }
}
