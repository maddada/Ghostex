//! A coordinator that asks the user with its agent's own question tool (Claude's AskUserQuestion,
//! Codex's request_user_input, and every other ask tool whose card Ghostex reads) sends a ping
//! instead: each question becomes an ordinary Needs you to-do (the one `ghostex needs-you add`
//! makes, its choices as answer buttons and the recommended one starred), and the tool is answered
//! at once with "Sent to the user as Q<n>. Carry on; the answer comes as a message." The user's
//! answer reaches the coordinator as a message, like any to-do's.
//!
//! CDXC:Coordinators 2026-12-03 DECISION:
//! A coordinator asked the user with its built-in question tool, and its turn stopped until the
//! user answered, so its threads' reports and other messages waited in its queue. The playbook
//! already said "never with your built-in question tool", but nothing held it to that. The user
//! picked two fixes together: A, turn the call into a ping (this file), and B, start a coordinator
//! without the tool where its agent lets a tool be turned off at launch
//! (`coordinator_question_tool_off`, for Claude `--disallowedTools AskUserQuestion`). A stays for
//! the agents B cannot reach and for a coordinator started before B (promoted while running, or
//! started by an older Ghostex); with B on, A simply never fires for Claude.
//! Two routes answer the tool:
//! - A Claude-contract hook's PreToolUse (Claude, OpenClaude) is refused with the ping as its
//!   reason (`hook_question_ping`), before any card is stored, so the question never shows in the
//!   chat.
//! - Everywhere else (Native Chat on every agent, Ghostex's hook-free watchers, other agents'
//!   hooks), the question card is answered the moment it is stored, through the chat's own answer
//!   path, with the ping as each question's typed answer (`observe_question_card`). A card that
//!   takes no typed answer is left for the user as before, and so is one whose answer fails (its
//!   to-dos are taken back).
//!
//! A question the to-do checks refuse (the same refusals `needs-you add` gives, PR #1060) answers
//! the tool with the refusal, so the coordinator asks again the right way.
//! Only a session with a coordinator record is touched; threads and ordinary sessions keep their
//! question tool.
//! SEE-ALSO: server/src/server/agent_http.rs (where both run), server/src/agent_hooks/notify_runtime.rs
//! (prints the refusal), server/src/session_needs_you/api.rs (`add_question_item`),
//! server/src/coordinators/playbook.md ("Asking the user").

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::domain::DomainRepository;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::server::AppState;
use crate::session_chat::{SessionChatInteractivePrompt, SessionChatQuestion};

/// The key of `/api/ingestAgentHookEvent`'s result that carries the ping for the hook to print.
pub(crate) const QUESTION_PING_RESULT_KEY: &str = "questionPing";

/// The hook agents whose PreToolUse answer can refuse a tool with a reason the agent reads
/// (Claude's hook contract, which OpenClaude ships verbatim).
const DENYING_HOOK_AGENTS: &[&str] = &["claude", "openclaude"];

/// How long a question is remembered once filed, so the same call reported again (a Native host
/// reports its waiting request on every sync, a hook and a watcher may both see it, and a later
/// event of the same call adds its tool id) files nothing twice. A card still waiting stays
/// remembered this long; one the ping answered only for `ANSWERED_GRACE`, so the same question
/// asked again later is a new call.
const SEEN_FOR: Duration = Duration::from_secs(10 * 60);
const ANSWERED_GRACE: Duration = Duration::from_secs(30);
/// A question the hook refused is remembered this long (the refusal leaves nothing waiting).
const REFUSED_FOR: Duration = Duration::from_secs(2 * 60);

/// Claude marks its recommended option by ending the label with this.
const RECOMMENDED_SUFFIX: &str = "(recommended)";

/// The Claude tool a coordinator starts without, where its agent lets it be turned off at launch.
pub(crate) const CLAUDE_QUESTION_TOOL: &str = "AskUserQuestion";

/// Each remembered question's key, with when it is forgotten and what the tool was answered.
fn seen() -> &'static Mutex<HashMap<String, (Instant, String)>> {
    static SEEN: OnceLock<Mutex<HashMap<String, (Instant, String)>>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
}

/// The session and the questions' own words: the tool id is not on every event of a call.
fn call_key(project_id: &str, session_id: &str, questions: &[SessionChatQuestion]) -> String {
    let words = questions
        .iter()
        .map(|question| question.question.trim())
        .collect::<Vec<_>>()
        .join("\n");
    format!("{project_id}\u{1f}{session_id}\u{1f}{words}")
}

/// What the tool was answered when this question was filed lately.
fn already_answered(key: &str) -> Option<String> {
    let mut seen = seen()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    seen.retain(|_, (until, _)| *until > now);
    seen.get(key).map(|(_, text)| text.clone())
}

fn remember(key: String, text: &str, keep: Duration) {
    seen()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(key, (Instant::now() + keep, text.to_string()));
}

fn read_text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn is_coordinator(db: &rusqlite::Connection, project_id: &str, session_id: &str) -> bool {
    matches!(
        super::read_coordinator(db, project_id, session_id),
        Ok(Some(_))
    )
}

/// "Q12", "Q12 and Q13", "Q12, Q13 and Q14".
fn joined(tags: &[String]) -> String {
    match tags {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// What the tool answers: where each question went, and why any did not.
fn ping_text(tags: &[String], refusals: &[String]) -> String {
    let mut text = match tags {
        [] => String::new(),
        [one] => format!("Sent to the user as {one}. Carry on; the answer comes as a message."),
        _ => format!(
            "Sent to the user as {}. Carry on; the answers come as messages.",
            joined(tags)
        ),
    };
    for refusal in refusals {
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(refusal);
    }
    text
}

/// One question as the to-do `needs-you add` would make of it: its title, detail, answers and
/// recommended answer.
fn todo_of(question: &SessionChatQuestion) -> (String, String, Vec<String>, String) {
    const MAX_TITLE: usize = 190;
    let words = question
        .question
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut detail = Vec::new();
    let title = if words.chars().count() > MAX_TITLE {
        detail.push(words.clone());
        let mut cut = words.chars().take(MAX_TITLE).collect::<String>();
        if let Some(space) = cut.rfind(' ') {
            cut.truncate(space);
        }
        format!("{}…", cut.trim_end())
    } else {
        words
    };
    let mut recommended = String::new();
    let mut answers = Vec::new();
    for (index, option) in question.options.iter().enumerate() {
        let label = option.label.trim();
        let cut = label.len().checked_sub(RECOMMENDED_SUFFIX.len());
        let label = match cut.filter(|cut| {
            label.is_char_boundary(*cut) && label[*cut..].eq_ignore_ascii_case(RECOMMENDED_SUFFIX)
        }) {
            Some(cut) => {
                let plain = label[..cut].trim().to_string();
                recommended = plain.clone();
                plain
            }
            None => label.to_string(),
        };
        if label.is_empty() {
            continue;
        }
        if question.recommended == Some(index) && recommended.is_empty() {
            recommended = label.clone();
        }
        if let Some(description) = option
            .description
            .as_deref()
            .map(str::trim)
            .filter(|description| !description.is_empty())
        {
            detail.push(format!("{label}: {description}"));
        }
        answers.push(label);
    }
    if question.multi_select && answers.len() > 1 {
        detail.push("More than one can apply: Reply with each one you pick.".to_string());
    }
    (title, detail.join("\n"), answers, recommended)
}

/// Files each question as a to-do. Returns the text the tool answers with and the tags filed.
fn file_questions(
    state: &AppState,
    db: &rusqlite::Connection,
    project_id: &str,
    session_id: &str,
    questions: &[SessionChatQuestion],
) -> (String, Vec<String>) {
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let mut tags = Vec::new();
    let mut refusals = Vec::new();
    for question in questions {
        let (title, detail, answers, recommended) = todo_of(question);
        match crate::session_needs_you::add_question_item(
            state,
            db,
            &repository,
            project_id,
            session_id,
            &title,
            &detail,
            answers,
            &recommended,
        ) {
            Ok(tag) => tags.push(tag),
            Err(error) => refusals.push(format!(
                "Not sent to the user (\"{title}\"): {} Ask it again with `ghostex needs-you add` instead of your question tool.",
                error.message
            )),
        }
    }
    (ping_text(&tags, &refusals), tags)
}

/// A ping is logged with the agent activity diagnostics; a card the ping could not answer always
/// (it is a warning).
fn log(state: &AppState, event: &str, details: Value) {
    let unanswered = event.ends_with("Unanswered");
    let _ = state.logger.log_routine(
        crate::logging::DiagnosticLogScenario::AgentActivity,
        GxserverLogInput {
            level: if unanswered {
                LogLevel::Warn
            } else {
                LogLevel::Info
            },
            event: event.to_string(),
            server_id: Some(state.metadata.server_id.clone()),
            request_id: None,
            client: None,
            duration_ms: None,
            error: None,
            details: Some(details),
        },
    );
}

/// For a coordinator's question tool call reaching a Claude-contract hook's PreToolUse: files its
/// questions as to-dos and returns what the hook refuses the tool with. The call's tool fields are
/// taken out of `params`, so the rest of the ingest stores no question card for it. `None` for
/// every other event, agent and session.
pub(crate) fn hook_question_ping(
    state: &AppState,
    db: &rusqlite::Connection,
    params: &mut Map<String, Value>,
) -> Option<String> {
    if params.contains_key(crate::hookless_activity::OBSERVER_MARK) {
        return None;
    }
    let event = read_text(params, "eventName")?;
    if !event.eq_ignore_ascii_case("PreToolUse") {
        return None;
    }
    let agent = crate::agent_hooks::event_mapping::normalized_hook_agent_key(
        read_text(params, "agentName").unwrap_or_default(),
    );
    if !DENYING_HOOK_AGENTS.contains(&agent.as_str()) {
        return None;
    }
    let Some(SessionChatInteractivePrompt::Question { questions, .. }) =
        crate::session_chat::derive_session_chat_prompt(
            read_text(params, "toolName"),
            params.get("toolInput"),
            Some(event),
        )
    else {
        return None;
    };
    let project_id = read_text(params, "projectId")?.to_string();
    let session_id = read_text(params, "sessionId")?.to_string();
    if !is_coordinator(db, &project_id, &session_id) {
        return None;
    }
    let key = call_key(&project_id, &session_id, &questions);
    let text = match already_answered(&key).filter(|text| !text.is_empty()) {
        Some(text) => text,
        None => {
            let (text, tags) = file_questions(state, db, &project_id, &session_id, &questions);
            remember(key, &text, REFUSED_FOR);
            log(
                state,
                "coordinator.questionToolPing",
                json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                    "agent": agent,
                    "route": "hookRefusal",
                    "tags": tags,
                }),
            );
            text
        }
    };
    for field in ["toolName", "toolInput", "sessionChatPrompt"] {
        params.remove(field);
    }
    Some(text)
}

/// After `/api/ingestAgentHookEvent` stored a question card on a coordinator: files its questions
/// as to-dos and answers the card through the chat's own answer path with the ping, so the
/// coordinator's turn goes on. A card that takes no typed answer is left for the user.
pub(crate) fn observe_question_card(state: &AppState, result: &Value) {
    if result
        .get("sessionChatPromptChanged")
        .and_then(Value::as_bool)
        != Some(true)
    {
        return;
    }
    let Some(session) = result.get("session") else {
        return;
    };
    let Some(SessionChatInteractivePrompt::Question {
        questions,
        tool_use_id,
    }) = crate::agents::session_chat_prompt_setting(session)
        .as_deref()
        .and_then(crate::session_chat::parse_stored_session_chat_prompt)
    else {
        return;
    };
    let (Some(project_id), Some(session_id)) = (
        session.get("projectId").and_then(Value::as_str),
        session.get("sessionId").and_then(Value::as_str),
    ) else {
        return;
    };
    // A typed answer is what the ping is: a question that takes none (Pi's `allowCustom: false`,
    // Claude's preview layout in a terminal, where typed text is only a note) stays the user's.
    let native = crate::acp::session_is_acp(session);
    if questions.is_empty()
        || questions.iter().any(|question| {
            question.allow_custom == Some(false) || (question.preview_layout && !native)
        })
    {
        return;
    }
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    if !is_coordinator(&db, project_id, session_id) {
        return;
    }
    let key = call_key(project_id, session_id, &questions);
    if already_answered(&key).is_some() {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let (text, tags) = file_questions(state, &db, project_id, session_id, &questions);
    remember(key.clone(), &text, SEEN_FOR);
    log(
        state,
        "coordinator.questionToolPing",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "route": "cardAnswer",
            "native": native,
            "tags": tags,
        }),
    );
    let selections = questions
        .iter()
        .map(|_| json!({ "indices": [], "other": text }))
        .collect::<Vec<_>>();
    let params = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "kind": "question",
        "toolUseId": tool_use_id,
        "selections": selections,
    });
    let state = state.clone();
    let seen_key = key;
    let key = (project_id.to_string(), session_id.to_string());
    runtime.spawn(async move {
        let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
            &state,
            None,
            "/api/answerSessionChatPrompt".to_string(),
            uuid::Uuid::new_v4().to_string(),
            &json!({ "params": params }),
        )
        .await;
        if routed.response.status().is_success() {
            remember(seen_key, "", ANSWERED_GRACE);
            return;
        }
        // The card stays for the user to answer in the chat as before, so the to-dos that would
        // ask the same thing twice are taken back.
        log(
            &state,
            "coordinator.questionToolPingUnanswered",
            json!({ "projectId": key.0, "sessionId": key.1, "tags": tags }),
        );
        let worker = state.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(db) = crate::storage::open_gxserver_database(&worker.paths) else {
                return;
            };
            let repository = DomainRepository::new(&db, worker.metadata.server_id.as_str());
            for tag in &tags {
                let _ = crate::session_needs_you::drop_ghostex_item(
                    &worker,
                    &db,
                    &repository,
                    &key.0,
                    &key.1,
                    tag,
                );
            }
        })
        .await;
    });
}

/// `command` with the coordinator's question tool turned off at launch, where its agent lets a
/// tool be turned off: Claude's `--disallowedTools AskUserQuestion`. A Native Chat's
/// `ghostex acp-host` command takes no Claude flags; its host turns the tool off itself
/// (acp/driver_claude.rs). Every other command, agent and session as it is.
///
/// CDXC:Coordinators 2026-12-03 WHY: B of the fix above. Codex has no flag that removes
/// `request_user_input` (Plan mode always offers it; `default_mode_request_user_input` is already
/// off by default), and no other agent a coordinator runs on has a launch flag to disallow one
/// tool, so they rely on the ping.
pub(crate) fn coordinator_question_tool_off(family: Option<&str>, command: &str) -> String {
    let trimmed = command.trim_end();
    if family != Some("claude")
        || trimmed.is_empty()
        || crate::acp::acp_family_from_launch_command(trimmed).is_some()
        || trimmed
            .split_whitespace()
            .any(|word| word.trim_matches(['\'', '"']) == CLAUDE_QUESTION_TOOL)
    {
        return command.to_string();
    }
    format!("{trimmed} --disallowedTools {CLAUDE_QUESTION_TOOL}")
}

/// Whether this process runs as a coordinator's agent (or its Native host): the role Ghostex
/// exports when the coordinator's terminal starts (launch_env.rs).
pub(crate) fn launched_as_coordinator() -> bool {
    std::env::var(super::COORDINATOR_ROLE_ENV).as_deref() == Ok("coordinator")
}
