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

/// The key of `/api/ingestAgentHookEvent`'s result that carries a PreToolUse denial reason for a
/// coordinator tool blocked at runtime (for example, built-in subagent tools).
pub(crate) const COORDINATOR_TOOL_REFUSAL_RESULT_KEY: &str = "coordinatorToolRefusal";

/// The reason returned when a coordinator calls a built-in harness subagent tool instead of
/// starting a Ghostex worker thread.
pub(crate) const COORDINATOR_SUBAGENT_REFUSAL_REASON: &str = "Coordinators never use built-in subagent tools. Start a Ghostex worker thread with `ghostex coordinator start-thread` instead so the work stays tracked in the user's Inbox and work items.";

/// The hook agents whose PreToolUse answer can refuse a tool with a reason the agent reads
/// (Claude's hook contract, which OpenClaude ships verbatim).
const DENYING_HOOK_AGENTS: &[&str] = &["claude", "openclaude"];

/// Claude and OpenClaude built-in subagent/workflow tools forbidden for coordinators.
const CLAUDE_SUBAGENT_TOOLS: &[&str] = &["Agent", "Task", "Workflow"];

/// Antigravity built-in subagent/workflow tools forbidden for coordinators. `swarm` is also
/// blocked for any action other than `status` or `kill` (so a newly promoted coordinator can
/// still inspect or shut down an existing swarm).
const ANTIGRAVITY_SUBAGENT_TOOLS: &[&str] = &["invoke_subagent", "define_subagent", "run_workflow"];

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

/// All Claude tools a coordinator starts without: its built-in question tool plus its built-in
/// subagent/workflow tools (`AskUserQuestion,Agent,Task,Workflow`). Passed as a single
/// comma-separated value to `--disallowedTools` so the variadic option never eats later args.
pub(crate) const CLAUDE_COORDINATOR_DISALLOWED_TOOLS: &str = "AskUserQuestion,Agent,Task,Workflow";

/// Slim built-in tool whitelist for Coordinator v2 Claude sessions (`--tools`).
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User picked `slim-coordinator-instructions` + `strip-unused-tools-skills` + `no-raw-image-reads`
/// (Q1094) after the 74-hour real-world audit of `Ghostex PM v2` showed an 82k-token post-compaction
/// floor dominated by 84 KB repo `AGENTS.md`, 37.5 KB `Artifact` + unused coding tool schemas,
/// 21.3 KB `skill_listing`, and 18.5 KB non-connector MCP bloat. Limiting built-ins to the six
/// coordination/read tools (paired with `--setting-sources user`, `--strict-mcp-config`,
/// `claudeMdExcludes`, and `skillOverrides` -> `"off"` while keeping `/compact` intact) drops the
/// post-compaction floor by more than half without touching v1 coordinators, worker threads, or
/// Ghostex connectors.
pub(crate) const CLAUDE_V2_COORDINATOR_TOOLS: &str = "Bash,Read,Glob,Grep,WebFetch,WebSearch";

/// Defense-in-depth disallowed tools for Coordinator v2 Claude sessions, covering older Claude CLIs
/// that do not advertise `--tools` as well as any deferred coding/subagent tools.
pub(crate) const CLAUDE_V2_COORDINATOR_DISALLOWED_TOOLS: &str = "AskUserQuestion,Agent,Task,Workflow,Artifact,ArtifactComments,ArtifactData,Edit,Write,NotebookEdit,Skill,SendMessage,ScheduleWakeup,ReportFindings,ListAgents,DesignSync,EnterPlanMode,ExitPlanMode,EnterWorktree,ExitWorktree,TodoWrite,TaskCreate,TaskUpdate,TaskList,TaskGet,TaskOutput,TaskStop,CronCreate,CronDelete,CronList,RemoteTrigger,Monitor,LSP";

/// Claude Code bundled coding/research skills turned off on Coordinator v2 sessions via
/// `skillOverrides` (never using `--disable-slash-commands`, which also disables `/compact`).
pub(super) const CLAUDE_V2_COORDINATOR_DISABLED_BUNDLED_SKILLS: &[&str] = &[
    "advisor",
    "batch",
    "claude-api",
    "claude-approvals",
    "code-review",
    "dataviz",
    "debug",
    "deep-research",
    "design",
    "design-sync",
    "fewer-permission-prompts",
    "loop",
    "plugin-authoring",
    "run",
    "run-skill-generator",
    "schedule",
    "simplify",
    "update-config",
    "verify",
    "workflow-authoring",
];

const CLAUDE_COORDINATOR_DISALLOWED_TOOL_LIST: &[&str] =
    &[CLAUDE_QUESTION_TOOL, "Agent", "Task", "Workflow"];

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
                "Not sent to the user (\"{title}\"): {} Use `ghostex show` for a question with pictures, explained choices or extra text. Use `ghostex needs-you add` only for a short standalone question.",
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
    // Autopilot's supervisor asks nobody in its own chat (`autopilot::never_asks`).
    if crate::autopilot::is_supervisor_project_id(&project_id) {
        for field in ["toolName", "toolInput", "sessionChatPrompt"] {
            params.remove(field);
        }
        return Some(crate::autopilot::NOBODY_READS_THIS_CHAT.to_string());
    }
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
    let supervisor = crate::autopilot::never_asks(session);
    if !supervisor && !is_coordinator(&db, project_id, session_id) {
        return;
    }
    let key = call_key(project_id, session_id, &questions);
    if already_answered(&key).is_some() {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let (text, tags) = if supervisor {
        (
            crate::autopilot::NOBODY_READS_THIS_CHAT.to_string(),
            Vec::new(),
        )
    } else {
        file_questions(state, &db, project_id, session_id, &questions)
    };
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

/// For a coordinator's built-in subagent tool call reaching a PreToolUse hook (Claude, OpenClaude,
/// or Antigravity): returns the refusal reason so the hook blocks the call before it runs and
/// points the coordinator at `ghostex coordinator start-thread`. Returns `None` for worker threads,
/// ordinary sessions, observer events, and non-subagent tools.
///
/// CDXC:Coordinators 2026-12-09 DECISION:
/// User (W185): "Please tell the coordinator to never use the native subagents that come with its
/// harness, like Claude Code, Codex, or Antigravity, for example. They come with subagents. We
/// should not use those if we are the coordinator thread. We should use the worker threads in case
/// we need something like this, because worker threads work better with our inbox and with the
/// work items paradigm that we have here."
/// Launch flags block them up front where the harness offers a flag (Claude `--disallowedTools`,
/// Codex `--disable multi_agent` / `multi_agent_v2` via `codex features list`); this PreToolUse
/// guard enforces the same rule for Antigravity (which has no CLI flag to disable subagents, in
/// default profile where Ghostex's hooks run) and for promoted or already-running Claude and
/// OpenClaude coordinators. Worker threads and ordinary sessions keep their subagents.
pub(crate) fn hook_subagent_refusal(
    state: &AppState,
    db: &rusqlite::Connection,
    params: &Map<String, Value>,
) -> Option<&'static str> {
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
    let blocked_tool = match agent.as_str() {
        "claude" | "openclaude" => read_text(params, "toolName")
            .filter(|tool| CLAUDE_SUBAGENT_TOOLS.contains(tool))
            .map(str::to_string),
        "antigravity" => {
            let tool_call = params.get("toolCall").and_then(Value::as_object);
            let tool = tool_call
                .and_then(|call| call.get("name"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .or_else(|| read_text(params, "toolName"));
            match tool {
                Some(name) if ANTIGRAVITY_SUBAGENT_TOOLS.contains(&name) => Some(name.to_string()),
                Some("swarm") => {
                    let action = tool_call
                        .and_then(|call| call.get("action"))
                        .and_then(Value::as_str)
                        .map(str::trim);
                    (!matches!(action, Some("kill" | "status"))).then(|| "swarm".to_string())
                }
                _ => None,
            }
        }
        _ => None,
    }?;
    let project_id = read_text(params, "projectId")?;
    let session_id = read_text(params, "sessionId")?;
    if !is_coordinator(db, project_id, session_id) {
        return None;
    }
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    if !super::control::config(db, &(project_id.into(), session_id.into()))
        .ok()
        .and_then(|c| c.block_subagents)
        .unwrap_or_else(|| {
            super::customize::coordinator_blocks_subagents(&state.paths, &repository, project_id)
        })
    {
        return None;
    }
    log(
        state,
        "coordinator.subagentToolRefused",
        json!({
            "projectId": project_id,
            "sessionId": session_id,
            "agent": agent,
            "tool": blocked_tool,
        }),
    );
    Some(COORDINATOR_SUBAGENT_REFUSAL_REASON)
}

/// `command` with the coordinator's disallowed tools turned off at launch, where its agent lets
/// them be turned off:
/// - Claude: `--disallowedTools AskUserQuestion,Agent,Task,Workflow` (only tools not already
///   present in `command`).
/// - Codex: `--disable multi_agent` / `--disable multi_agent_v2` for each feature listed by the
///   installed `codex features list` (only features not already disabled in `command`).
/// A Native Chat's `ghostex acp-host` command takes no agent flags; its host turns the same tools
/// and features off itself (`acp/driver_claude/`, `acp/driver_codex/`, `acp/spec.rs`).
/// Every other command, agent, worker thread, and ordinary session is left as it is.
///
/// CDXC:Coordinators 2026-12-03 WHY: B of the question-ping fix above. Codex has no flag that
/// removes `request_user_input`, so Codex relies on the ping for questions.
/// CDXC:Coordinators 2026-12-09 WHY: W185 extends the same launch hook to disable native subagents
/// for Claude (`Agent`, `Task`, `Workflow`) and Codex (`multi_agent`, `multi_agent_v2`).
/// Antigravity (`agy` / `agy acp`) has no launch flag to disable subagents, so it relies on the
/// playbook rule and `hook_subagent_refusal` above (when Ghostex hooks are active).
pub(crate) fn coordinator_launch_tools_off(family: Option<&str>, command: &str) -> String {
    let trimmed = command.trim_end();
    if trimmed.is_empty() || crate::acp::acp_family_from_launch_command(trimmed).is_some() {
        return command.to_string();
    }
    match family {
        Some("claude") => {
            let missing: Vec<&str> = CLAUDE_COORDINATOR_DISALLOWED_TOOL_LIST
                .iter()
                .copied()
                .filter(|tool| {
                    !trimmed.split_whitespace().any(|word| {
                        word.trim_matches(['\'', '"'])
                            .split(',')
                            .any(|item| item == *tool)
                    })
                })
                .collect();
            if missing.is_empty() {
                command.to_string()
            } else {
                format!("{trimmed} --disallowedTools {}", missing.join(","))
            }
        }
        Some("codex") => {
            let features = crate::agents::coordinator_codex_disabled_features();
            let tokens: Vec<&str> = trimmed.split_whitespace().collect();
            let mut out = trimmed.to_string();
            for feature in features {
                let already_disabled = tokens.windows(2).any(|pair| {
                    pair[0] == "--disable" && pair[1].trim_matches(['\'', '"']) == feature
                }) || trimmed.contains(&format!("features.{feature}=false"));
                if !already_disabled {
                    out.push_str(" --disable ");
                    out.push_str(&feature);
                }
            }
            out
        }
        _ => command.to_string(),
    }
}

/// Whether this process runs as a coordinator's agent (or its Native host): the role Ghostex
/// exports when the coordinator's terminal starts (launch_env.rs).
pub(crate) fn launched_as_coordinator() -> bool {
    std::env::var(super::COORDINATOR_ROLE_ENV).as_deref() == Ok("coordinator")
}

/// Whether this process runs as a Coordinator v2 session's agent (or its Native host).
pub(crate) fn launched_as_v2_coordinator() -> bool {
    launched_as_coordinator()
        && std::env::var(super::COORDINATOR_GENERATION_ENV).as_deref() == Ok("v2")
}

/// Codex CLI config override that skips preloading repository `AGENTS.md` on Coordinator v2
/// sessions (Q1115 `quick-wins-plus-rollover-spike`): worker threads still load repo `AGENTS.md`
/// automatically, while coordinators keep their context floor slim.
pub(crate) const CODEX_SKIP_PROJECT_DOC_CONFIG: &str = "project_doc_max_bytes=0";

/// `claudeMdExcludes` glob patterns that stop Claude Code from preloading the project repository's
/// `CLAUDE.md` and `AGENTS.md` into a Coordinator v2 session while keeping the user's own
/// `~/.claude/CLAUDE.md` intact (Q1094 `slim-coordinator-instructions`).
pub(crate) fn claude_v2_coordinator_md_excludes(cwd: Option<&str>) -> Vec<Value> {
    let Some(cwd) = cwd.map(str::trim).filter(|path| !path.is_empty()) else {
        return Vec::new();
    };
    let normalized = cwd.replace('\\', "/");
    let root = normalized.trim_end_matches('/');
    if root.is_empty() {
        return Vec::new();
    }
    vec![
        json!(format!("{root}/CLAUDE.md")),
        json!(format!("{root}/AGENTS.md")),
        json!(format!("{root}/**/CLAUDE.md")),
        json!(format!("{root}/**/AGENTS.md")),
    ]
}

/// `skillOverrides` map turning off installed user/agent skills and bundled coding skills on a
/// Coordinator v2 session without touching built-in REPL commands like `/compact` or `/clear`
/// (Q1094 `strip-unused-tools-skills`). A skill is a folder (or a link to one): a plain file beside
/// them, such as a README, is none. What a typed `/skill` does instead: skill_to_thread.rs.
pub(crate) fn claude_v2_coordinator_skill_overrides(home: &std::path::Path) -> Map<String, Value> {
    let mut overrides = Map::new();
    for skill in CLAUDE_V2_COORDINATOR_DISABLED_BUNDLED_SKILLS {
        overrides.insert((*skill).to_string(), json!("off"));
    }
    for dir in [
        home.join(".claude").join("skills"),
        home.join(crate::agent_skills::CANONICAL_AGENT_SKILLS_DIR),
    ] {
        for name in ghostex_agent_sync::fsx::child_names(&dir) {
            if !name.is_empty() && !name.starts_with('.') && dir.join(&name).is_dir() {
                overrides.insert(name, json!("off"));
            }
        }
    }
    overrides
}
