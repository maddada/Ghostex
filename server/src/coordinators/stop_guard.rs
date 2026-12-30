//! Stop-hook guard and plain-report fallback for long replies in chat (Q642, "B. Stop check
//! before finishing + fallback", coordinators and their threads only).
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User (live-page-guards Q642):
//! - For agents with a blocking Stop hook (Claude, OpenClaude, Codex): before a coordinator or
//!   thread finishes a turn with a reply over a few lines and no Live page, block the Stop (at
//!   most once per turn, never looping) with a note telling it to put the report on a Live page.
//! - For agents without a blocking Stop hook (or when hooks are off / hook-free, or if a blocked
//!   turn still ends long): Ghostex turns the long reply into a v2 status Live page itself (layout B since Q686, report_page.rs)
//!   and publishes it into the session's Inbox (`awaitsSeen: true`), keeping older phones (11.2.1+)
//!   and existing chats working.
//! - Applies only to coordinators and their active threads; standalone sessions are untouched.
//!
//! The Stop check pipeline (`STOP_CHECKS`) is structured as a slice of independent check functions
//! so future Stop checks (such as pages published with `ghostex show` but never pasted into the
//! reply) can be added in one place without duplicating hook wiring or loop guards.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Map, Value};

use crate::domain::DomainRepository;
use crate::logging::{GxserverLogInput, LogLevel};
use crate::presentation::read_runtime_text;
use crate::server::AppState;
use crate::session_chat::{SessionChatBlock, SessionChatMessage, SessionChatRole};

use super::records::{now_iso, read_coordinator, read_thread};
use super::suggestion_sections::suggestion_cards;

/// Key in `/api/ingestAgentHookEvent`'s result carrying a Stop hook block reason.
pub(crate) const STOP_BLOCK_RESULT_KEY: &str = "stopBlockReason";

/// Agents whose `Stop` hook reads `{"decision": "block", "reason": "..."}` from stdout and
/// continues the turn instead of stopping.
const BLOCKING_STOP_HOOK_AGENTS: &[&str] = &["claude", "openclaude", "codex"];

/// Non-empty prose line threshold (outside fenced code blocks) that counts as "over a few lines".
const LONG_REPLY_LINES: usize = 8;

/// Tighter prose line ceiling for Coordinator v2 chat replies: a short answer is the answer and its
/// reason in up to four lines, with a Live page for the rest (Q4006, the 2026-12-30 decision on
/// role.rs `COORDINATOR_V2_REPLY_FORMAT`).
const LONG_REPLY_LINES_V2_COORDINATOR: usize = 4;

/// Tighter visible prose character ceiling for Coordinator v2 chat replies.
const LONG_REPLY_CHARS_V2_COORDINATOR: usize = 420;

/// Prose character threshold (outside fenced code blocks) for Coordinator v1 replies.
pub(crate) const LONG_REPLY_CHARS: usize = 600;

/// Prose character threshold (outside fenced code blocks, counting visible Markdown link labels
/// rather than raw URLs) for Coordinator v2 replies (GitHub #1534, user pick
/// `fix-v2-defaults-only` on Q1081).
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// GitHub #1534 (@cagatay-io): 600 raw chars counted full Markdown URLs and blocked normal 4-line
/// German answers, while worker threads without `item done` were still forced to build HTML status
/// pages. User picked `fix-v2-defaults-only` (Q1081, no v1 changes and no new settings UI): on
/// Coordinator v2, strip Markdown link URL targets before counting chars, raise the v2 ceiling to
/// 1,000 chars (keeping 8 lines), and stop forcing v2 worker threads to build status pages on
/// ordinary replies unless the task explicitly requested `--page "<title>"`.
pub(crate) const LONG_REPLY_CHARS_V2: usize = 1_000;

/// Fallback cooldown for the once-per-turn loop guard when a session has no `workingStartedAt`.
const FALLBACK_TURN_LOCK: Duration = Duration::from_secs(60);

/// How long in-memory blocked-turn stamps are retained.
const BLOCKED_TURN_TTL: Duration = Duration::from_secs(30 * 60);

/// Tail window read when resolving the newest assistant reply from the transcript.
const TRANSCRIPT_TAIL_LIMIT: usize = 40;

/// Maximum time window before now when checking whether the session already published a page
/// during this turn (avoids auto-converting when the agent already ran `ghostex show`).
const RECENT_PUBLISH_WINDOW_MS: i64 = 3 * 60 * 1_000;

/// Whether the guarded session is a coordinator or one of its threads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StopRole {
    Coordinator,
    Thread,
}

/// Shared context passed to every Stop guard check.
pub(crate) struct StopCheckContext<'a> {
    #[allow(dead_code)]
    pub(crate) state: &'a AppState,
    #[allow(dead_code)]
    pub(crate) db: &'a Connection,
    #[allow(dead_code)]
    pub(crate) project_id: &'a str,
    #[allow(dead_code)]
    pub(crate) session_id: &'a str,
    pub(crate) role: StopRole,
    #[allow(dead_code)]
    pub(crate) session: &'a Value,
    pub(crate) reply: &'a str,
    #[allow(dead_code)]
    pub(crate) reply_identity: &'a str,
    /// The words of the user's message this turn leaves without an answer.
    unanswered: Option<&'a str>,
}

/// One pre-finish Stop check. Returning `Some(reason)` blocks the Stop (at most once per turn)
/// and delivers `reason` back to the agent.
type StopCheckFn = fn(&StopCheckContext<'_>) -> Option<String>;

/// Ordered Stop checks for coordinators and their threads. Extend this list to add new Stop-time
/// checks (for example, pages published with `ghostex show` that were not pasted into the reply).
const STOP_CHECKS: &[StopCheckFn] = &[
    check_users_message_without_answer,
    check_long_reply_without_page,
    check_stopped_without_a_word,
];

#[derive(Clone, Debug)]
struct BlockedTurn {
    at: Instant,
    turn_stamp: Option<String>,
    reply_identity: String,
}

fn blocked_turns() -> &'static Mutex<HashMap<(String, String), BlockedTurn>> {
    static BLOCKED: OnceLock<Mutex<HashMap<(String, String), BlockedTurn>>> = OnceLock::new();
    BLOCKED.get_or_init(Mutex::default)
}

fn already_blocked(
    project_id: &str,
    session_id: &str,
    turn_stamp: Option<&str>,
    reply_identity: &str,
) -> bool {
    let mut map = blocked_turns()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let now = Instant::now();
    map.retain(|_, entry| now.duration_since(entry.at) < BLOCKED_TURN_TTL);
    let Some(entry) = map.get(&(project_id.to_string(), session_id.to_string())) else {
        return false;
    };
    if let Some(stamp) = turn_stamp {
        if entry.turn_stamp.as_deref() == Some(stamp) {
            return true;
        }
    }
    if !reply_identity.is_empty() && entry.reply_identity == reply_identity {
        return true;
    }
    turn_stamp.is_none() && now.duration_since(entry.at) < FALLBACK_TURN_LOCK
}

fn remember_blocked(
    project_id: &str,
    session_id: &str,
    turn_stamp: Option<String>,
    reply_identity: String,
) {
    let mut map = blocked_turns()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    map.insert(
        (project_id.to_string(), session_id.to_string()),
        BlockedTurn {
            at: Instant::now(),
            turn_stamp,
            reply_identity,
        },
    );
}

/// Returns `Coordinator` or `Thread` when `(project_id, session_id)` belongs to a coordinator or
/// one of its unresolved threads, and `None` for ordinary standalone sessions.
pub(crate) fn session_stop_role(
    db: &Connection,
    project_id: &str,
    session_id: &str,
) -> Option<StopRole> {
    if matches!(read_coordinator(db, project_id, session_id), Ok(Some(_))) {
        return Some(StopRole::Coordinator);
    }
    if matches!(
        read_thread(db, project_id, session_id),
        Ok(Some(ref thread)) if !thread.is_resolved()
    ) {
        return Some(StopRole::Thread);
    }
    None
}

/// Evaluates `STOP_CHECKS` on an incoming `/api/ingestAgentHookEvent` `Stop` event for
/// hook-capable agents (`claude`, `openclaude`, `codex`). Returns `Some(reason)` when the Stop
/// must be blocked and retried (at most once per turn).
pub(crate) fn hook_stop_block(
    state: &AppState,
    db: &Connection,
    params: &Map<String, Value>,
) -> Option<String> {
    if params.contains_key(crate::hookless_activity::OBSERVER_MARK) {
        return None;
    }
    // Only a real blocking CLI Stop hook (`notify_runtime.rs`) sets `canBlockStop: true`; Native
    // Chat (`acp/host/`) and observers never block here and instead fall through to the
    // turn-end plain-report fallback.
    if params.get("canBlockStop").and_then(Value::as_bool) != Some(true) {
        return None;
    }
    let event_name = read_text(params, "eventName")?;
    if !event_name.eq_ignore_ascii_case("stop") {
        return None;
    }
    let agent = read_text(params, "agentName")?.to_ascii_lowercase();
    if !BLOCKING_STOP_HOOK_AGENTS.contains(&agent.as_str()) {
        return None;
    }
    // Never loop: if the agent says a Stop hook already triggered this continuation, allow Stop.
    if params
        .get("stopHookActive")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return None;
    }
    // Mid-turn progress Stop while background tasks continue is not the final reply.
    if params
        .get("background_tasks")
        .and_then(Value::as_array)
        .is_some_and(|tasks| !tasks.is_empty())
    {
        return None;
    }
    let project_id = read_text(params, "projectId")?;
    let session_id = read_text(params, "sessionId")?;
    let role = session_stop_role(db, project_id, session_id)?;
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let session = repository.get_session(project_id, session_id).ok()??;
    let turn_stamp = session
        .pointer("/runtimeSettings/workingStartedAt")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string);

    // A coordinator that ends without a word has no reply to read, and may still owe one. (Claude
    // and Codex say the last words with the event, so none means there were none.)
    let (reply_identity, reply) = match reply_for_stop_hook(params, &session) {
        Some(reply) => reply,
        None if role == StopRole::Coordinator && agent != "openclaude" => Default::default(),
        None => return None,
    };
    let unanswered = (role == StopRole::Coordinator
        && (reply.is_empty() || super::is_quiet_ack_text(&reply)))
    .then(|| message_without_answer(&session))
    .flatten();
    // Every "ok" reads the same, so the message it left open tells one from the next.
    let reply_identity = unanswered
        .as_ref()
        .map_or(reply_identity, |(id, _)| unanswered_identity(id));
    if already_blocked(
        project_id,
        session_id,
        turn_stamp.as_deref(),
        &reply_identity,
    ) {
        return None;
    }

    let ctx = StopCheckContext {
        state,
        db,
        project_id,
        session_id,
        role,
        session: &session,
        reply: &reply,
        reply_identity: &reply_identity,
        unanswered: unanswered.as_ref().map(|(_, words)| words.as_str()),
    };
    for check in STOP_CHECKS {
        if let Some(reason) = check(&ctx) {
            remember_blocked(project_id, session_id, turn_stamp, reply_identity);
            let _ = state.logger.log_routine(
                crate::logging::DiagnosticLogScenario::AgentActivity,
                GxserverLogInput {
                    level: LogLevel::Info,
                    event: "coordinatorStopGuardBlocked".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(serde_json::json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                        "agent": agent,
                        "role": format!("{role:?}"),
                    })),
                },
            );
            return Some(reason);
        }
    }
    None
}

/// Returns the v2 coordinator key owning `(project_id, session_id)` (itself for a v2 coordinator,
/// or its parent coordinator for a v2 worker thread), or `None` for v1 sessions.
fn v2_coordinator_key_for(
    db: &Connection,
    project_id: &str,
    session_id: &str,
    role: StopRole,
) -> Option<(String, String)> {
    match role {
        StopRole::Coordinator => {
            let key = (project_id.to_string(), session_id.to_string());
            super::v2_rollout::is_coordinator_v2(db, &key).then_some(key)
        }
        StopRole::Thread => {
            let thread = read_thread(db, project_id, session_id).ok()??;
            let coord_key = (thread.coordinator_project_id, thread.coordinator_session_id);
            super::v2_rollout::is_coordinator_v2(db, &coord_key).then_some(coord_key)
        }
    }
}

/// The per-project switches (project_checks.rs) of the coordinator `(project_id, session_id)`
/// belongs to: its own project, or for a thread its coordinator's.
fn reply_checks_for(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    role: StopRole,
) -> super::ProjectChecks {
    let coordinator_project = match role {
        StopRole::Coordinator => project_id.to_string(),
        StopRole::Thread => read_thread(db, project_id, session_id)
            .ok()
            .flatten()
            .map_or_else(
                || project_id.to_string(),
                |thread| thread.coordinator_project_id,
            ),
    };
    let repository = DomainRepository::new(db, state.metadata.server_id.as_str());
    let coord_sid = match role {
        StopRole::Coordinator => session_id.to_string(),
        StopRole::Thread => read_thread(db, project_id, session_id)
            .ok()
            .flatten()
            .map(|t| t.coordinator_session_id)
            .unwrap_or_default(),
    };
    super::control::checks(&state.paths, &repository, &coordinator_project, &coord_sid)
}

/// Whether `reply` is long under the limits in effect: the project's own (project_checks.rs),
/// else Ghostex's for the coordinator's version.
fn is_long_reply_for(reply: &str, role: StopRole, v2: bool, checks: &super::ProjectChecks) -> bool {
    match (checks.max_lines, checks.max_chars) {
        (None, None) if v2 => is_long_reply_without_page_for_v2(reply, role),
        (None, None) => is_long_reply_without_page(reply, role),
        (lines, chars) => is_long_reply_without_page_with_limit(
            reply,
            role,
            lines.unwrap_or(LONG_REPLY_LINES),
            chars.unwrap_or(if v2 {
                LONG_REPLY_CHARS_V2
            } else {
                LONG_REPLY_CHARS
            }),
            v2,
            false,
        ),
    }
}

/// Checks that a worker of a Coordinator v2 does not stop without telling its coordinator anything
/// (worker_words.rs). Agents without a Stop hook get the same question as a message when their turn
/// has ended (server/coordinator_runtime/deliver.rs).
fn check_stopped_without_a_word(ctx: &StopCheckContext<'_>) -> Option<String> {
    if ctx.role != StopRole::Thread {
        return None;
    }
    let thread = (ctx.project_id.to_string(), ctx.session_id.to_string());
    let coordinator = v2_coordinator_key_for(ctx.db, ctx.project_id, ctx.session_id, ctx.role)?;
    if !super::thread_was_told(ctx.db, &thread, super::TELL_COMMAND)
        || super::peek_thread_finished_or_asked(&thread)
        || crate::owner_asks::waits_for_user(ctx.session)
        || super::task_wait::active(ctx.session)
    {
        return None;
    }
    let repository = DomainRepository::new(ctx.db, ctx.state.metadata.server_id.as_str());
    // Ghostex wakes it when its cloud subworkers are done.
    if crate::claude_cloud::waits_on_cloud_subworkers(ctx.db, &repository, &thread) {
        return None;
    }
    let heals = super::control::config(ctx.db, &coordinator)
        .ok()
        .and_then(|config| config.auto_heal)
        .unwrap_or_else(|| {
            super::coordinator_auto_heal_enabled(&ctx.state.paths, &repository, &coordinator.0)
        });
    if !heals {
        return None;
    }
    let prompt = newest_prompt(ctx.session);
    if prompt.as_deref().is_some_and(super::is_users_own_prompt)
        || super::is_past_its_work(
            ctx.db,
            &coordinator,
            "",
            &thread,
            prompt
                .as_deref()
                .and_then(super::prompt_reply_to)
                .as_deref(),
        )
    {
        return None;
    }
    super::ask_before_stop(ctx.db, &thread, chrono::Utc::now().timestamp_millis())
        .unwrap_or(false)
        .then(|| super::ask_for_a_word(false))
}

/// The newest prompt the session took.
fn newest_prompt(session: &Value) -> Option<String> {
    super::drift::transcript_tail(session)?
        .iter()
        .rev()
        .filter(|message| message.role == SessionChatRole::User && !message.queued)
        .map(text_of)
        .find(|text| !text.trim().is_empty())
}

/// The user's newest message to a coordinator whose turn ended without an answer to it: its id and
/// the words the user typed. `None` when the turn held no message of the user, when it says more
/// than "ok" anywhere, or when what the user sent asks for no words (a tapped answer).
fn message_without_answer(session: &Value) -> Option<(String, String)> {
    let since = crate::session_status::working_started_ms(
        session.pointer("/runtimeSettings/agentActivity"),
    );
    unanswered(&super::drift::transcript_tail(session)?, since)
}

fn unanswered(messages: &[SessionChatMessage], since: Option<i64>) -> Option<(String, String)> {
    let newest = messages.iter().rposition(|message| {
        !message.queued && message.role != SessionChatRole::System && !text_of(message).is_empty()
    })?;
    // The closing "ok", where it is written already.
    let end = if messages[newest].role == SessionChatRole::Assistant
        && super::is_quiet_ack_text(&text_of(&messages[newest]))
    {
        newest
    } else {
        messages.len()
    };
    let turn = crate::session_chat_joined_report::turn_before_ack(
        messages,
        end,
        since,
        true,
        super::is_internal_coordinator_wake_text,
    );
    if turn.answer.is_some() {
        return None;
    }
    let asked = &messages[turn.asked?];
    let words = super::extract_recordable_request_text(&text_of(asked))?;
    Some((asked.id.clone(), words))
}

/// Whether the newest message to a coordinator is [`still_waits_note`]: what it says next is its
/// answer to the user.
pub(super) fn asked_for_answer(messages: &[SessionChatMessage]) -> bool {
    use ghostex_gx_chat_core::transcript::internal_wake::STILL_WAITS_OPEN;
    messages
        .iter()
        .rev()
        .find(|message| message.role == SessionChatRole::User && !message.queued)
        .is_some_and(|message| text_of(message).contains(STILL_WAITS_OPEN))
}

/// What a coordinator is told when it left the user's message without an answer.
pub(super) fn still_waits_note(words: &str) -> String {
    use ghostex_gx_chat_core::transcript::internal_wake::{STILL_WAITS_END, STILL_WAITS_OPEN};
    // On one line: the chat knows this note by having no blank line in it.
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut excerpt: String = words.chars().take(160).collect();
    if excerpt.len() < words.len() {
        excerpt.push('\u{2026}');
    }
    format!("{STILL_WAITS_OPEN}{excerpt}\". Your turn ended without one. Answer them in this chat now: one line naming what you started, or the answer and its reason in at most four short lines. {STILL_WAITS_END}")
}

/// Checks that a coordinator's turn with a message of the user in it does not end with only "ok".
///
/// CDXC:Coordinators 2026-12-30 DECISION:
/// User, of a coordinator that ignored one message and left the next with no answer: "I like A and B", A being "Always a line back": every message they type gets a reply under it, one line is enough, and if the coordinator stops without one, Ghostex sends it back to answer. In a week of real chats 5 of 521 typed messages ended with only "ok", as the coordinator is told to end a report's turn, and one of those the user had asked for: so it is sent back once per turn, and may then say "ok" again.
fn check_users_message_without_answer(ctx: &StopCheckContext<'_>) -> Option<String> {
    let words = ctx.unanswered?;
    reply_checks_for(ctx.state, ctx.db, ctx.project_id, ctx.session_id, ctx.role)
        .reminders
        .then(|| still_waits_note(words))
}

/// What [`already_blocked`] knows a turn by that left the user's message `id` open.
fn unanswered_identity(id: &str) -> String {
    format!("unanswered:{id}")
}

/// [`check_users_message_without_answer`] for a chat whose Stop hook did not send its agent back
/// (one without such a hook, or in Native Chat): it gets the same words as a message, once for each
/// message of the user.
fn ask_for_the_missing_answer(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    session: &Value,
    reply: &str,
) {
    if !super::is_quiet_ack_text(reply)
        || !reply_checks_for(state, db, project_id, session_id, StopRole::Coordinator).reminders
    {
        return;
    }
    if let Some((id, words)) = message_without_answer(session) {
        let identity = unanswered_identity(&id);
        let sent_back = blocked_turns()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&(project_id.to_string(), session_id.to_string()))
            .is_some_and(|turn| turn.reply_identity == identity);
        if sent_back {
            return;
        }
        remember_blocked(project_id, session_id, None, identity);
        crate::server::enqueue_active_send(
            db,
            crate::server::PendingActiveSend {
                target: (project_id.to_string(), session_id.to_string()),
                remote_server_id: None,
                message: still_waits_note(&words),
                request_id: format!("unanswered:{session_id}:{id}"),
                scope_sync: None,
            },
        );
    }
}

/// Checks whether a coordinator or thread reply is long with no Live page attached.
fn check_long_reply_without_page(ctx: &StopCheckContext<'_>) -> Option<String> {
    let checks = reply_checks_for(ctx.state, ctx.db, ctx.project_id, ctx.session_id, ctx.role);
    if !checks.reply_length_check {
        return None;
    }
    let v2_coord = v2_coordinator_key_for(ctx.db, ctx.project_id, ctx.session_id, ctx.role);
    // Coordinator v2 worker threads: do not force a Live status page on ordinary reports to the
    // coordinator (they use `item done` for silent Done cards); only block when the task
    // explicitly requested a named `--page "<title>"` that has not been shown yet (GitHub #1534).
    if ctx.role == StopRole::Thread {
        if let Some(ref coord_key) = v2_coord {
            if !is_long_reply_for(ctx.reply, ctx.role, true, &checks) {
                return None;
            }
            if super::digest::peek_thread_handled_status(&(
                ctx.project_id.to_string(),
                ctx.session_id.to_string(),
            )) || published_page_this_turn(
                ctx.state,
                ctx.db,
                ctx.project_id,
                ctx.session_id,
                ctx.session,
                ctx.role,
            ) || reply_links_own_published_page(
                ctx.state,
                ctx.db,
                ctx.project_id,
                ctx.session_id,
                ctx.session,
                ctx.role,
                ctx.reply,
            ) {
                return None;
            }
            // CDXC:Coordinators 2026-12-10 DECISION:
            // User (W261 Q1219 "Ask for the page only when finishing"): a thread still at work (its
            // reply has an In progress or Kicked off section) is not told to make its requested page
            // at every long turn, which made thin early pages; `item done` still refuses to finish
            // while the page is unshown.
            if super::report_page::reply_still_working(ctx.reply) {
                return None;
            }
            let thread_key = (ctx.project_id.to_string(), ctx.session_id.to_string());
            if let Some(page_title) =
                super::coming_pages::unshown_page_title_for_thread(ctx.db, coord_key, &thread_key)
            {
                return Some(format!(
                    "This task asked for the Live page \"{page_title}\". Make it of ready-made parts (`ghostex visual parts`) and publish it with `ghostex show <page.json>` before ending your turn."
                ));
            }
            return None;
        }
    }

    if !is_long_reply_for(ctx.reply, ctx.role, v2_coord.is_some(), &checks) {
        return None;
    }
    if ctx.role == StopRole::Thread
        && super::digest::peek_thread_handled_status(&(
            ctx.project_id.to_string(),
            ctx.session_id.to_string(),
        ))
    {
        return None;
    }
    if published_page_this_turn(
        ctx.state,
        ctx.db,
        ctx.project_id,
        ctx.session_id,
        ctx.session,
        ctx.role,
    ) || reply_links_own_published_page(
        ctx.state,
        ctx.db,
        ctx.project_id,
        ctx.session_id,
        ctx.session,
        ctx.role,
        ctx.reply,
    ) {
        return None;
    }
    let lines = prose_line_count(&without_code(ctx.reply));
    Some(match ctx.role {
        StopRole::Coordinator => {
            if v2_coord.is_some() {
                format!(
                    "Your reply is long ({lines} lines). Answer the user in at most four short lines: the answer and its reason. Put the rest, and any pictures, on a Live page (`ghostex coordinator start-thread --page \"<title>\"`, or `ghostex show` for one that is ready) and say in the answer that it is coming. Put catches or approvals in Inbox > Pings (`item ask` / `needs-you add`), never repeat the same text in chat and an Inbox card, never write `Needs you:` / `Done:` / `Since last time:` sections in chat, and reply only `ok` on internal wakes."
                )
            } else {
                format!(
                    "Your reply is long ({lines} lines) with no Live page. Build a page from your items with `ghostex coordinator item page` (or make one of ready-made parts, `ghostex visual parts`, and run `ghostex show <page.json>`), then reply with its ```visual block and a 1-2 line summary."
                )
            }
        }
        StopRole::Thread => format!(
            "Your reply is long ({lines} lines) with no Live page. Build a v2 status page with `ghostex visual build` and publish it directly with `ghostex show <file.html>` (auto-checked and routed to the user's Statuses Inbox), then reply in 1-3 short lines."
        ),
    })
}

/// Fallback (Option C) for agents without a blocking Stop hook (or when hooks are off / a blocked
/// turn still finishes with a long reply): turns the finished long reply into a v2 status Live page
/// (layout B, built in report_page.rs) and publishes it into the session's Inbox (`awaitsSeen: true`).
pub(crate) fn maybe_auto_convert_long_reply(state: &AppState, project_id: &str, session_id: &str) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let Some(role) = session_stop_role(&db, project_id, session_id) else {
        return;
    };
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let Ok(Some(session)) = repository.get_session(project_id, session_id) else {
        return;
    };
    if crate::session_chat_follower::session_chat_hook_working(&session) {
        return;
    }
    let Some((identity, reply)) = newest_reply_from_session(&session) else {
        return;
    };
    if read_converted_identity(&db, project_id, session_id).as_deref() == Some(identity.as_str()) {
        return;
    }
    if role == StopRole::Coordinator {
        ask_for_the_missing_answer(state, &db, project_id, session_id, &session, &reply);
    }
    // Coordinators: each `💡` section of a coordinator's reply becomes one silent `Suggestion:` card
    // under Statuses (`suggestion_cards`).
    if role == StopRole::Coordinator {
        extract_and_post_suggestions(state, &db, &repository, project_id, session_id, &reply);
    }
    let v2_coord = v2_coordinator_key_for(&db, project_id, session_id, role);
    // Coordinator v2 worker threads do not auto-wrap ordinary coordinator reports into fallback
    // status pages in the user's Inbox (GitHub #1534, Q1081).
    if role == StopRole::Thread {
        if let Some(coord_key) = &v2_coord {
            let worker = (project_id.to_string(), session_id.to_string());
            if super::progress_row::note_thread_progress(&db, coord_key, &worker, &reply) {
                record_converted_identity(&db, project_id, session_id, &identity);
            }
            return;
        }
    }
    // CDXC:Coordinators 2026-12-23 DECISION (Q1129 `one-place-no-auto-mirror`):
    // User (Maestro PM feedback on S32 + Q1129): "u repeated the same thing in the chat and in the
    // card u sent me". Stop auto-mirroring a v2 coordinator's direct chat answer into a second
    // Inbox Finished card or fallback status Live page while the chat bubble stays visible.
    // Supersedes the 2026-12-18 Q1125 `acp-reply-guard` auto-card mirror: direct Q&A stays in chat
    // unless the coordinator explicitly posts via `ghostex coordinator answer` (with a 1-line chat
    // pointer) or `ghostex show`. (`💡` suggestions above still extract silently.)
    if role == StopRole::Coordinator && v2_coord.is_some() {
        record_converted_identity(&db, project_id, session_id, &identity);
        return;
    }
    let checks = reply_checks_for(state, &db, project_id, session_id, role);
    if !checks.reply_length_check || !is_long_reply_for(&reply, role, v2_coord.is_some(), &checks) {
        return;
    }
    // If this session already handled Inbox delivery during this turn (worker `item done`
    // auto-status, `needs-you status`, or a direct-published status or question Live page), do not
    // wrap its reply into a duplicate fallback status page (CDXC:Coordinators 2026-12-09 below).
    let worker_already_handled = role == StopRole::Thread
        && super::digest::peek_thread_handled_status(&(
            project_id.to_string(),
            session_id.to_string(),
        ));
    if worker_already_handled
        || published_page_this_turn(state, &db, project_id, session_id, &session, role)
        || reply_links_own_published_page(
            state, &db, project_id, session_id, &session, role, &reply,
        )
    {
        record_converted_identity(&db, project_id, session_id, &identity);
        return;
    }

    // CDXC:Coordinators 2026-12-12 DECISION (Q1105-Q1107 `block-fallback-midstep`):
    // User: "whenever he asks for something and it has a bunch of steps, the middle steps are also
    // sending messages to him, which shouldn't appear in the inbox. We should only show a message in
    // the inbox when the whole task is done." Never auto-wrap a long reply into an Inbox
    // Finished/Seen status page when the reply signals remaining work or the thread's attached
    // work item / multi-step group is still open.
    if super::report_page::reply_still_working(&reply)
        || super::report_page::reply_signals_remaining_work(&reply)
    {
        if role == StopRole::Thread {
            if let Ok(Some(thread)) = read_thread(&db, project_id, session_id) {
                let coord_key = (thread.coordinator_project_id, thread.coordinator_session_id);
                let worker = (project_id.to_string(), session_id.to_string());
                let _ = super::progress_row::note_thread_progress(&db, &coord_key, &worker, &reply);
            }
        }
        record_converted_identity(&db, project_id, session_id, &identity);
        return;
    }
    if role == StopRole::Thread {
        if let Ok(Some(thread)) = read_thread(&db, project_id, session_id) {
            let coord_key = (thread.coordinator_project_id, thread.coordinator_session_id);
            if let Ok(all_items) = super::work::list_work_items(&db, &coord_key) {
                if super::completion_gate::thread_midstep_hold_reason(
                    &all_items, project_id, session_id,
                )
                .is_some()
                {
                    let worker = (project_id.to_string(), session_id.to_string());
                    let _ =
                        super::progress_row::note_thread_progress(&db, &coord_key, &worker, &reply);
                    record_converted_identity(&db, project_id, session_id, &identity);
                    return;
                }
            }
        }
    }

    let session_title = session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("Coordinator");
    let task = match role {
        StopRole::Thread => read_thread(&db, project_id, session_id)
            .ok()
            .flatten()
            .map(|thread| thread.task),
        StopRole::Coordinator => None,
    };
    let built = super::report_page::fallback_status_page(task.as_deref(), session_title, &reply)
        .ok_or_else(|| "no title that says what happened".to_string())
        .and_then(|(title, raw_html)| {
            crate::visual_pages::prepare_page(&raw_html, Path::new("/"))
                .map(|prepared| (title, prepared.html))
        })
        .and_then(|(title, html)| match auto_page_refusal(&title, &html) {
            Some(refusal) => Err(refusal),
            None => Ok((title, html)),
        });
    let (title, html) = match built {
        Ok(page) => page,
        Err(refusal) => {
            // The reply stays in the chat as it is; this reply is not tried again.
            record_converted_identity(&db, project_id, session_id, &identity);
            let _ = state.logger.log_routine(
                crate::logging::DiagnosticLogScenario::AgentActivity,
                GxserverLogInput {
                    level: LogLevel::Info,
                    event: "coordinatorStopGuardAutoReportPageSkipped".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(serde_json::json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                        "reason": refusal,
                        "role": format!("{role:?}"),
                    })),
                },
            );
            return;
        }
    };
    let session_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        project_id,
        session_id,
    );
    let shared_state = std::sync::Arc::new(state.clone());
    match crate::visual_pages::publish_page(
        &shared_state,
        &title,
        &html,
        Some(&session_ref),
        None,
        true,
    ) {
        Ok(page_id) => {
            record_converted_identity(&db, project_id, session_id, &identity);
            let _ = state.logger.log_routine(
                crate::logging::DiagnosticLogScenario::AgentActivity,
                GxserverLogInput {
                    level: LogLevel::Info,
                    event: "coordinatorStopGuardAutoReportPage".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(serde_json::json!({
                        "projectId": project_id,
                        "sessionId": session_id,
                        "pageId": page_id,
                        "title": title,
                        "role": format!("{role:?}"),
                    })),
                },
            );
        }
        Err(_) => {}
    }
}

/// Why the page built from a long reply must not be published: the checks `ghostex show` runs
/// before publishing (generic title, question placement, and the six-size Chrome check, which
/// fails a page that shows none of its text), with no way to skip them.
///
/// CDXC:Coordinators 2026-12-07 DECISION:
/// User, of a status page Ghostex built from a coordinator's reply that showed up blank: "wtf is this status page? it's completely blank ... ???? please never again". A page Ghostex builds by itself is published only when it passes every check `ghostex show` runs; when a check fails or cannot run (no Chrome on this computer), no page is published and the reply stays in the chat. Narrows the 2026-12-06 Q642 fallback above.
fn auto_page_refusal(title: &str, html: &str) -> Option<String> {
    if let Some(refusal) = crate::visual_pages::generic_title_refusal(title) {
        return Some(refusal);
    }
    if let Some(refusal) = crate::visual_pages::internal_id_title_refusal(title) {
        return Some(refusal);
    }
    if let Some(refusal) = crate::visual_pages::question_placement_refusal(html) {
        return Some(refusal);
    }
    if let Some(refusal) = crate::visual_pages::page_look_refusal(html, false) {
        return Some(refusal);
    }
    match crate::ghostex_cli::visual_page_check::check_for_show(html) {
        Ok(report) => report.blocking.into_iter().next(),
        Err(error) => Some(format!("the page check could not run: {error}")),
    }
}

/// Whether `reply` is a long text wall (over a few lines, over `LONG_REPLY_CHARS` prose chars, or
/// containing a multi-row Markdown table) with no Live page or question form attached (v1 limits).
pub(crate) fn is_long_reply_without_page(reply: &str, role: StopRole) -> bool {
    is_long_reply_without_page_with_limit(
        reply,
        role,
        LONG_REPLY_LINES,
        LONG_REPLY_CHARS,
        false,
        true,
    )
}

/// Same as [`is_long_reply_without_page`] with Coordinator v2 defaults (tighter 4-line / 420-char
/// chat limits for v2 coordinators per Q1123/Q1125, keeping 8-line / 1,000-char limits for v2
/// worker threads per GitHub #1534, counted over visible Markdown text with link URLs stripped).
pub(crate) fn is_long_reply_without_page_for_v2(reply: &str, role: StopRole) -> bool {
    let (lines, chars) = match role {
        StopRole::Coordinator => (
            LONG_REPLY_LINES_V2_COORDINATOR,
            LONG_REPLY_CHARS_V2_COORDINATOR,
        ),
        StopRole::Thread => (LONG_REPLY_LINES, LONG_REPLY_CHARS_V2),
    };
    is_long_reply_without_page_with_limit(reply, role, lines, chars, true, true)
}

/// `tables_count`: a multi-row Markdown table makes a reply long on Ghostex's own limits only;
/// with the project's own limits (project_checks.rs) only its lines and characters count.
fn is_long_reply_without_page_with_limit(
    reply: &str,
    role: StopRole,
    line_limit: usize,
    char_limit: usize,
    strip_link_urls: bool,
    tables_count: bool,
) -> bool {
    let lower = reply.to_ascii_lowercase();
    if lower.contains("```visual")
        || lower.contains("```html")
        || lower.contains("<html")
        || lower.contains("```questions")
    {
        return false;
    }
    if role == StopRole::Thread && mentions_html_page_file(&lower) {
        return false;
    }
    let prose = without_code(reply);
    let trimmed = prose.trim();
    if trimmed.is_empty() {
        return false;
    }
    let counted_chars = if strip_link_urls {
        visible_markdown_text(trimmed).chars().count()
    } else {
        trimmed.chars().count()
    };
    if prose_line_count(trimmed) > line_limit || counted_chars > char_limit {
        return true;
    }
    tables_count && has_markdown_table(trimmed)
}

/// Replaces Markdown link syntax `[label](url)` with its visible `label` so raw GitHub/Live-page
/// URLs do not count against the Coordinator v2 reply character ceiling (GitHub #1534).
fn visible_markdown_text(prose: &str) -> String {
    let mut out = String::with_capacity(prose.len());
    let mut rest = prose;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after_open = &rest[open + 1..];
        let matched = after_open.find("](").and_then(|close_label| {
            let label = &after_open[..close_label];
            if label.contains('[') || label.contains('\n') {
                return None;
            }
            let after_paren = &after_open[close_label + 2..];
            let close_url = after_paren.find(')')?;
            let url = &after_paren[..close_url];
            if url.contains('\n') {
                return None;
            }
            Some((label, close_label + 2 + close_url + 1))
        });
        if let Some((label, consumed)) = matched {
            out.push_str(label);
            rest = &after_open[consumed..];
        } else {
            out.push('[');
            rest = after_open;
        }
    }
    out.push_str(rest);
    out
}

fn mentions_html_page_file(lower: &str) -> bool {
    lower
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | '`' | '<' | '>')
        })
        .any(|token| {
            let clean = token.trim_end_matches([',', '.', ';', ':']);
            (clean.ends_with(".html") || clean.ends_with(".htm"))
                && !clean.starts_with("http://")
                && !clean.starts_with("https://")
                && clean.len() > 5
        })
}

fn without_code(markdown: &str) -> String {
    let mut out = Vec::new();
    let mut fenced = false;
    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.push(line);
        }
    }
    out.join("\n")
}

fn prose_line_count(prose: &str) -> usize {
    prose.lines().filter(|line| !line.trim().is_empty()).count()
}

fn has_markdown_table(prose: &str) -> bool {
    let mut table_rows = 0usize;
    let mut has_sep = false;
    for line in prose.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('|') && trimmed.ends_with('|') && trimmed.len() >= 4 {
            table_rows += 1;
            let body = trimmed.trim_matches('|');
            if body.chars().all(|c| matches!(c, '-' | ':' | '|' | ' ')) && body.contains("---") {
                has_sep = true;
            }
        }
    }
    has_sep && table_rows >= 3
}

fn read_text<'a>(params: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    params
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn reply_for_stop_hook(params: &Map<String, Value>, session: &Value) -> Option<(String, String)> {
    if let Some(text) = params
        .get("lastAssistantMessage")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let identity = format!("hook:{}:{:016x}", text.len(), fnv1a(text.as_bytes()));
        return Some((identity, text.to_string()));
    }
    // Fall back to reading the transcript tail (preferring the hook payload's path when present).
    let mut merged = session.clone();
    if let Some(path) = read_text(params, "agentSessionPath") {
        if let Some(runtime) = merged.as_object_mut().and_then(|obj| {
            obj.entry("runtimeSettings")
                .or_insert_with(|| Value::Object(Map::new()))
                .as_object_mut()
        }) {
            runtime.insert(
                "agentSessionPath".to_string(),
                Value::String(path.to_string()),
            );
        }
    }
    newest_reply_from_session(&merged)
}

fn text_of(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.trim()),
            _ => None,
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn newest_reply_from_session(session: &Value) -> Option<(String, String)> {
    let agent = crate::session_chat::resolve_session_chat_transcript_agent(
        crate::session_chat_follower::session_chat_agent_for_session(session).as_deref(),
    )?;
    let path = crate::session_chat::resolve_session_chat_transcript_path_local(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let page = crate::session_chat::read_session_chat_tail_page_local(
        agent,
        &path,
        TRANSCRIPT_TAIL_LIMIT,
        None,
    )
    .ok()?;
    let messages = match &*page {
        crate::session_chat::SessionChatTailPage::Page { messages, .. } => messages,
        crate::session_chat::SessionChatTailPage::NotFound => return None,
    };
    let (message, text) = messages
        .iter()
        .rev()
        .filter(|message| !message.queued && message.role != SessionChatRole::System)
        .map(|message| (message, text_of(message)))
        .find(|(_, text)| !text.is_empty())?;
    (message.role == SessionChatRole::Assistant)
        .then(|| (format!("{}:{}", message.id, text.len()), text))
}

/// CDXC:Coordinators 2026-12-09 DECISION:
/// User (W186, after triage thread G130d published its "Triage" question Live page into Needs you
/// and Ghostex then also created a separate Statuses page "Triage (GitHub)" wrapping the worker's
/// reply): "you already sent me, as a ping, as needs you, the triage live page. In that case, you
/// do not need to send me again the status that you finished creating the live page. This doesn't
/// make any sense. I can already see the live page, so you don't need to say it again."
/// Worker threads under Coordinator v2 publish Live pages under their coordinator's session ref
/// (with `fromThread` set to the worker), and `take_thread_self_actions` can clear the in-memory
/// turn record before `maybe_auto_convert_long_reply` runs. So both the Stop guard and fallback
/// check the coordinator's published pages matching `fromThread` (as well as any own open Live
/// page linked in the reply), and `item done` skips posting a duplicate `Done:` card when no code
/// landed and an open question Live page Ping for the task is already in Needs you
/// (server/src/server/coordinator_runtime/).
fn turn_publish_floor_ms(session: &Value) -> i64 {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let recent_floor = now_ms.saturating_sub(RECENT_PUBLISH_WINDOW_MS);
    session
        .pointer("/runtimeSettings/workingStartedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis().min(recent_floor))
        .unwrap_or(recent_floor)
}

pub(crate) fn from_thread_matches(
    from_thread: Option<&Value>,
    project_id: &str,
    session_id: &str,
) -> bool {
    let Some(obj) = from_thread.and_then(Value::as_object) else {
        return false;
    };
    obj.get("projectId").and_then(Value::as_str) == Some(project_id)
        && obj.get("sessionId").and_then(Value::as_str) == Some(session_id)
}

/// Extracts distinct `/visual/<id>` Live page ids mentioned anywhere in `text`.
pub(crate) fn extract_visual_page_ids(text: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for raw in text.split(|c: char| {
        c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | '`' | '<' | '>')
    }) {
        if !raw.contains("/visual/") {
            continue;
        }
        let cleaned = raw.trim_end_matches([',', '.', ';', ':']);
        if let Some(id) = crate::visual_pages::page_id_of(cleaned) {
            if !ids.iter().any(|existing| existing == &id) {
                ids.push(id);
            }
        }
    }
    ids
}

/// Whether `page_id` is currently an active, unanswered, unretired question Live page sitting in
/// `(project_id, session_id)`'s Inbox Pings / Needs you (with at least one unwithdrawn tag).
pub(crate) fn is_open_question_page_ping(
    root_dir: &Path,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    page_id: &str,
) -> bool {
    let Some(summary) =
        crate::visual_pages::published_page_summary(root_dir, page_id, project_id, session_id)
    else {
        return false;
    };
    if summary.retired || summary.answered || summary.tags.is_empty() {
        return false;
    }
    let anchor_ms = summary.imported_ms.or(summary.created_ms).unwrap_or(0);
    let withdrawn =
        crate::session_chat_open_questions::read_withdrawn_tags(db, project_id, session_id);
    summary.tags.iter().any(|tag| {
        let upper = tag.to_ascii_uppercase();
        !withdrawn
            .get(&upper)
            .is_some_and(|withdrawn_at| *withdrawn_at >= anchor_ms)
    })
}

fn published_page_this_turn(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    session: &Value,
    role: StopRole,
) -> bool {
    let floor_ms = turn_publish_floor_ms(session);
    let ids =
        crate::session_chat_open_questions::read_published_page_ids(db, project_id, session_id);
    if ids.iter().rev().take(10).any(|id| {
        crate::visual_pages::published_page_summary(
            &state.paths.root_dir,
            id,
            project_id,
            session_id,
        )
        .is_some_and(|summary| {
            !summary.retired
                && summary
                    .created_ms
                    .is_some_and(|created| created >= floor_ms)
        })
    }) {
        return true;
    }
    if role == StopRole::Thread {
        if let Ok(Some(thread)) = read_thread(db, project_id, session_id) {
            let coord_ids = crate::session_chat_open_questions::read_published_page_ids(
                db,
                &thread.coordinator_project_id,
                &thread.coordinator_session_id,
            );
            if coord_ids.iter().rev().take(25).any(|id| {
                crate::visual_pages::published_page_summary(
                    &state.paths.root_dir,
                    id,
                    &thread.coordinator_project_id,
                    &thread.coordinator_session_id,
                )
                .is_some_and(|summary| {
                    !summary.retired
                        && from_thread_matches(summary.from_thread.as_ref(), project_id, session_id)
                        && summary
                            .created_ms
                            .is_some_and(|created| created >= floor_ms)
                })
            }) {
                return true;
            }
        }
    }
    false
}

/// True when `reply` links an unretired Live page published by this session (or by this thread
/// under its coordinator) that is either an open question page in Pings or was created this turn.
fn reply_links_own_published_page(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    session: &Value,
    role: StopRole,
    reply: &str,
) -> bool {
    let linked_ids = extract_visual_page_ids(reply);
    if linked_ids.is_empty() {
        return false;
    }
    let floor_ms = turn_publish_floor_ms(session);
    let coord_key = if role == StopRole::Thread {
        read_thread(db, project_id, session_id)
            .ok()
            .flatten()
            .map(|thread| (thread.coordinator_project_id, thread.coordinator_session_id))
    } else {
        None
    };
    linked_ids.iter().any(|id| {
        if let Some(summary) = crate::visual_pages::published_page_summary(
            &state.paths.root_dir,
            id,
            project_id,
            session_id,
        ) {
            if !summary.retired
                && (summary
                    .created_ms
                    .is_some_and(|created| created >= floor_ms)
                    || is_open_question_page_ping(
                        &state.paths.root_dir,
                        db,
                        project_id,
                        session_id,
                        id,
                    ))
            {
                return true;
            }
        }
        if let Some((ref coord_pid, ref coord_sid)) = coord_key {
            if let Some(summary) = crate::visual_pages::published_page_summary(
                &state.paths.root_dir,
                id,
                coord_pid,
                coord_sid,
            ) {
                if !summary.retired
                    && from_thread_matches(summary.from_thread.as_ref(), project_id, session_id)
                    && (summary
                        .created_ms
                        .is_some_and(|created| created >= floor_ms)
                        || is_open_question_page_ping(
                            &state.paths.root_dir,
                            db,
                            coord_pid,
                            coord_sid,
                            id,
                        ))
                {
                    return true;
                }
            }
        }
        false
    })
}

fn converted_metadata_key(project_id: &str, session_id: &str) -> String {
    format!("coordinatorAutoPage:{project_id}:{session_id}")
}

fn read_converted_identity(db: &Connection, project_id: &str, session_id: &str) -> Option<String> {
    db.query_row(
        "SELECT value FROM metadata WHERE key = ?1",
        [converted_metadata_key(project_id, session_id)],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .filter(|value| !value.trim().is_empty())
}

fn record_converted_identity(db: &Connection, project_id: &str, session_id: &str, identity: &str) {
    let _ = db.execute(
        "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
        rusqlite::params![
            converted_metadata_key(project_id, session_id),
            identity,
            now_iso()
        ],
    );
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Posts each `💡` section of a coordinator's final reply as one silent `Suggestion: <xyz>` note
/// under Statuses (deduplicated by title), at most five per reply.
fn extract_and_post_suggestions(
    state: &AppState,
    db: &Connection,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
    reply: &str,
) {
    for card in suggestion_cards(reply).into_iter().take(5) {
        let _ = crate::session_needs_you::add_auto_status_note_with_extras(
            state,
            db,
            repository,
            project_id,
            session_id,
            &card.title,
            &card.detail,
            "",
            "suggestion",
            "",
            crate::session_needs_you::StatusNoteExtras {
                rating: card.rating.to_string(),
                ..Default::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &str = "Ghostex thread report: finished its turn.";

    fn owed(entries: &[(&str, &str)]) -> Option<String> {
        let rows: Vec<SessionChatMessage> = entries
            .iter()
            .enumerate()
            .map(|(at, (role, text))| {
                serde_json::from_value(serde_json::json!({
                    "id": format!("row{at}"), "role": role, "source": "transcript",
                    "timestamp": at as i64 * 1_000, "byteOffset": at * 100,
                    "blocks": [{"type": "text", "text": text}],
                }))
                .expect("row")
            })
            .collect();
        unanswered(&rows, None).map(|(_, words)| words)
    }

    #[test]
    fn only_a_users_message_that_got_no_words_is_owed_an_answer() {
        let asked = ("user", "How far is the lake page?");
        let ok = ("assistant", "ok");
        let answer = ("assistant", "The lake page is half done.");
        let report = ("user", REPORT);
        let words = Some(asked.1.to_string());
        assert_eq!(owed(&[asked, ok]), words);
        assert_eq!(owed(&[asked, report, ok]), words);
        assert_eq!(owed(&[asked]), words, "it stopped without a word");
        assert_eq!(owed(&[asked, answer]), None);
        assert_eq!(owed(&[asked, answer, report, ok]), None);
        assert_eq!(owed(&[report, ok]), None);

        let note = still_waits_note(asked.1);
        assert!(super::super::is_internal_coordinator_wake_text(&note));
        assert!(super::super::is_internal_coordinator_wake_text(
            &still_waits_note(&"two\n\nparts ".repeat(40))
        ));
        // Asked for it, "ok" is the coordinator's word that no answer was wanted.
        assert_eq!(owed(&[asked, ok, ("user", &note), ok]), None);
        assert_eq!(owed(&[asked, ok, ("user", &note), answer]), None);
    }
}
