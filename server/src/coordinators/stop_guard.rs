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

/// Key in `/api/ingestAgentHookEvent`'s result carrying a Stop hook block reason.
pub(crate) const STOP_BLOCK_RESULT_KEY: &str = "stopBlockReason";

/// Agents whose `Stop` hook reads `{"decision": "block", "reason": "..."}` from stdout and
/// continues the turn instead of stopping.
const BLOCKING_STOP_HOOK_AGENTS: &[&str] = &["claude", "openclaude", "codex"];

/// Non-empty prose line threshold (outside fenced code blocks) that counts as "over a few lines".
const LONG_REPLY_LINES: usize = 8;

/// Tighter prose line ceiling for Coordinator v2 chat replies (CDXC:Coordinators 2026-12-18,
/// Q1123/Q1125 `inbox-plus-instant-qa` + `acp-reply-guard`): v2 coordinators keep chat to 1-line
/// start confirmations and 1-2 line instant Q&A, putting longer answers and status updates in Inbox.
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
}

/// One pre-finish Stop check. Returning `Some(reason)` blocks the Stop (at most once per turn)
/// and delivers `reason` back to the agent.
type StopCheckFn = fn(&StopCheckContext<'_>) -> Option<String>;

/// Ordered Stop checks for coordinators and their threads. Extend this list to add new Stop-time
/// checks (for example, pages published with `ghostex show` that were not pasted into the reply).
const STOP_CHECKS: &[StopCheckFn] = &[check_long_reply_without_page];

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
    // Chat (`acp/host.rs`) and observers never block here and instead fall through to the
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

    let (reply_identity, reply) = reply_for_stop_hook(params, &session)?;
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
                    "This task asked for the Live page \"{page_title}\". Build it with `ghostex visual build` and publish it with `ghostex show <file.html>` before ending your turn."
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
                    "Your reply is long ({lines} lines). Chat on Coordinator v2 is only for 1-line start confirmations (`Started: <what>.`) and 1-2 line instant Q&A. Put any catch or approval in Inbox > Pings (`item ask` / `needs-you add`), put opinions (\"what do you think?\") and longer answers or steps in Inbox (`ghostex coordinator answer \"<subject>: <short answer>\" --detail \"<markdown>\"` or a Live page with `ghostex show`, naming the subject in the title, covering one topic, and standing on its own without chat), never write `Needs you:` / `Done:` / `Since last time:` sections in chat, and reply only `ok` on internal wakes."
                )
            } else {
                format!(
                    "Your reply is long ({lines} lines) with no Live page. Build a page from your items with `ghostex coordinator item page` (or write one and run `ghostex show <file.html>`), then reply with its ```visual block and a 1-2 line summary."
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
            // CDXC:Coordinators 2026-12-18 DECISION (Q1125 `acp-reply-guard`):
            // Native Chat (ACP) coordinators skip `hook_stop_block` (`canBlockStop` is false), and
            // heading-less coordinator answers fail `fallback_status_page` with "no title that says
            // what happened". When a v2 coordinator writes a substantial direct answer to a user
            // message (not an internal wake, not a `start-thread` turn, and with no status/ask/page
            // already posted this turn), file a clean Markdown Inbox > Finished card automatically
            // so the answer is never trapped only in chat (without risking blank HTML pages).
            //
            // CDXC:Coordinators 2026-12-22 DECISION:
            // User (R480 on Ghostex PM v2, showing an auto-filed card titled "I like it, with one
            // condition: the icons you keep should never move when" with the same sentence repeated
            // underneath and zero mention of the rail): "yo when u give me a card like this i need
            // fucking context about what ur replying to homie. Pleas add that to the tittle so i
            // undersstand next tie". Every auto-filed card now carries the subject from the user's
            // request (or matching turn item) in its title, trims cleanly without cutting on a
            // dangling word, shows a short "You asked: …" context quote at the top of the card,
            // and drops an exact-match duplicate opening line from the body.
            if role == StopRole::Coordinator && v2_coord.is_some() {
                if let Some(context) =
                    auto_file_v2_answer_context(&db, &session, project_id, session_id, &reply)
                {
                    if let Some(card_title) =
                        derive_v2_answer_card_title(&reply, session_title, &context)
                    {
                        let body = strip_v2_echo_footer(&reply);
                        if !body.is_empty() {
                            let formatted =
                                format_v2_answer_card_body(&body, &card_title, &context);
                            let (detail, details) = split_v2_answer_for_card(&formatted);
                            let posted = crate::session_needs_you::add_auto_status_note_with_extras(
                                state,
                                &db,
                                &repository,
                                project_id,
                                session_id,
                                &card_title,
                                &detail,
                                "",
                                "status",
                                "",
                                crate::session_needs_you::StatusNoteExtras {
                                    details,
                                    allow_same_title: true,
                                    ..Default::default()
                                },
                            );
                            if let Some(tag) = posted {
                                record_converted_identity(&db, project_id, session_id, &identity);
                                let _ = state.logger.log_routine(
                                    crate::logging::DiagnosticLogScenario::AgentActivity,
                                    GxserverLogInput {
                                        level: LogLevel::Info,
                                        event: "coordinatorStopGuardAutoAnswerCard".to_string(),
                                        server_id: Some(state.metadata.server_id.clone()),
                                        request_id: None,
                                        client: None,
                                        duration_ms: None,
                                        error: None,
                                        details: Some(serde_json::json!({
                                            "projectId": project_id,
                                            "sessionId": session_id,
                                            "tag": tag,
                                            "title": card_title,
                                        })),
                                    },
                                );
                                return;
                            }
                            // The card was not stored (the Inbox is full, or the store failed): the
                            // reply is left unmarked so a later turn end can file it.
                            return;
                        }
                    }
                }
            }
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

/// Context extracted from the user prompt that triggered an auto-filed v2 answer card.
#[derive(Clone, Debug, Default)]
struct AutoAnswerContext {
    /// Clean single-line excerpt of what the user asked, for the card's "You asked:" line.
    user_question: String,
    /// Short plain-English subject derived from a matching turn work item or `user_question`.
    subject: Option<String>,
}

/// Decides whether a heading-less long v2 coordinator reply should be auto-filed as an Inbox >
/// Finished status card on turn end (e.g. Native Chat / ACP direct answers to user questions), and
/// returns the user-prompt context needed to give the card a subject-first title and quote line.
/// Returns `None` for internal wakes (handled by worker Inbox cards + drift), turns that launched
/// threads, or turns that already posted a status note or ask.
fn auto_file_v2_answer_context(
    db: &Connection,
    session: &Value,
    project_id: &str,
    session_id: &str,
    reply: &str,
) -> Option<AutoAnswerContext> {
    if super::is_quiet_ack_text(reply) {
        return None;
    }
    let prose = without_code(reply);
    let visible_chars = visible_markdown_text(prose.trim()).chars().count();
    let line_count = prose_line_count(&prose);
    if line_count < 5 && visible_chars < 450 {
        return None;
    }
    let messages = crate::notification_feed::body::tail_messages_within(session, 30)?;
    let join_text = |msg: &SessionChatMessage| {
        msg.blocks
            .iter()
            .filter_map(|block| match block {
                SessionChatBlock::Text { text } => Some(text.trim()),
                _ => None,
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let reply_idx = messages.iter().rposition(|msg| {
        msg.role == SessionChatRole::Assistant && !msg.queued && !join_text(msg).is_empty()
    })?;
    let prompt_idx = messages[..reply_idx].iter().rposition(|msg| {
        msg.role == SessionChatRole::User && !msg.queued && !join_text(msg).is_empty()
    })?;
    let prompt_raw = join_text(&messages[prompt_idx]);
    // Never auto-file a Finished card on an internal wake (thread report/note/pipeline):
    // workers already file their own Inbox results, and drift.rs reminds the coordinator to reply ok.
    if super::is_internal_coordinator_wake_text(&prompt_raw) {
        return None;
    }
    // Never auto-file a Finished card if the coordinator already started a thread, posted an
    // Inbox status/answer, or created an ask/ping during this turn.
    for msg in &messages[prompt_idx + 1..=reply_idx] {
        for block in &msg.blocks {
            if let SessionChatBlock::ToolCall { name, input, .. } = block {
                let lower_name = name.to_ascii_lowercase();
                if lower_name.contains("bash")
                    || lower_name.contains("shell")
                    || lower_name.contains("exec")
                {
                    let raw = input.get("command").or_else(|| input.get("cmd"));
                    let joined;
                    let cmd = match raw {
                        Some(Value::Array(parts)) => {
                            joined = parts
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>()
                                .join(" ");
                            joined.as_str()
                        }
                        Some(value) => value.as_str().unwrap_or_default(),
                        None => "",
                    };
                    // A command that only names one of these (`rg 'coordinator answer'`) posts
                    // nothing, so only a step that runs it counts.
                    if runs_ghostex_verb(
                        cmd,
                        &[
                            "coordinator start-thread",
                            "needs-you status",
                            "needs-you answer",
                            "coordinator answer",
                            "needs-you add",
                            "coordinator item ask",
                            "coordinator item done",
                            "show",
                        ],
                    ) {
                        return None;
                    }
                }
            }
        }
    }
    // Also skip if any status note or ask was recorded on this session after the turn started.
    let turn_started = session
        .pointer("/runtimeSettings/agentActivity/workingStartedAt")
        .or_else(|| session.pointer("/runtimeSettings/workingStartedAt"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let work_items =
        super::work::list_work_items(db, &(project_id.to_string(), session_id.to_string()))
            .unwrap_or_default();
    if !turn_started.is_empty() {
        let record = crate::session_needs_you::NeedsYouRecord::of(session);
        if record
            .statuses
            .iter()
            .any(|s| s.sent_at.as_str() >= turn_started)
            || record
                .open
                .iter()
                .any(|item| item.asked_at.as_str() >= turn_started)
        {
            return None;
        }
        if work_items.iter().any(|item| {
            item.asks
                .iter()
                .any(|ask| ask.asked_at.as_str() >= turn_started)
        }) {
            return None;
        }
    }
    let user_question = clean_user_question_excerpt(&prompt_raw);
    let subject = subject_from_turn_items(&work_items, turn_started, &user_question)
        .or_else(|| derive_subject_from_user_question(&user_question));
    Some(AutoAnswerContext {
        user_question,
        subject,
    })
}

/// Whether one of the shell `command`'s steps (split at `&&`, `||`, `;`, `|`, backticks, `$(` and
/// new lines) runs `ghostex <verb>` for one of `verbs`, rather than only mentioning it in an
/// argument.
fn runs_ghostex_verb(command: &str, verbs: &[&str]) -> bool {
    // A step may sit inside `bash -lc "…"`, `out=$(ghostex …)`, `if`/`do`, behind `VAR=value`
    // settings, or name the binary by path.
    let ghostex_rest = |step: &str| -> Option<String> {
        let words: Vec<&str> = step
            .split_whitespace()
            .map(|word| word.trim_matches(['"', '\'', '(', ')']))
            .collect();
        let at = words
            .iter()
            .position(|word| *word == "ghostex" || word.ends_with("/ghostex"))?;
        words[..at]
            .iter()
            .all(|word| {
                word.contains('=')
                    || matches!(
                        *word,
                        "env"
                            | "command"
                            | "exec"
                            | "sudo"
                            | "-c"
                            | "-lc"
                            | "if"
                            | "then"
                            | "else"
                            | "elif"
                            | "do"
                            | "time"
                            | "nohup"
                            | "!"
                    )
                    || word.ends_with("sh")
            })
            .then(|| words[at + 1..].join(" "))
    };
    let mut segments = Vec::new();
    for raw in command.split(['\n', ';', '|', '&', '`']) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        segments.push(trimmed);
        // Also inspect command substitutions like `n=$(ghostex coordinator start-thread …)`.
        let mut scan = trimmed;
        while let Some(idx) = scan.find("$(") {
            let after = scan[idx + 2..].trim_start();
            if !after.is_empty() {
                segments.push(after);
            }
            scan = after;
        }
    }
    segments.into_iter().filter_map(ghostex_rest).any(|rest| {
        let rest = rest.trim_start();
        verbs.iter().any(|verb| {
            rest.strip_prefix(verb)
                .is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
        })
    })
}

/// Strips `<ghostex-system>…</ghostex-system>`, image attachments, and Markdown link URLs from a
/// user prompt and collapses whitespace into a clean single-line question excerpt.
fn clean_user_question_excerpt(raw: &str) -> String {
    let mut stripped = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<ghostex-system>") {
        stripped.push_str(&rest[..start]);
        if let Some(end) = rest[start..].find("</ghostex-system>") {
            rest = &rest[start + end + "</ghostex-system>".len()..];
        } else {
            rest = "";
            break;
        }
    }
    stripped.push_str(rest);
    // Drop `<ghostex-page-answers ...>...</ghostex-page-answers>` envelopes if any reached here.
    if stripped.trim_start().starts_with("<ghostex-page-answers") {
        return String::new();
    }
    // Remove `[Image #N](path)` tokens before unwrapping normal Markdown links.
    let mut no_images = String::with_capacity(stripped.len());
    let mut scan = stripped.as_str();
    while let Some(pos) = scan.find("[Image #") {
        no_images.push_str(&scan[..pos]);
        let after = &scan[pos..];
        if let Some(close) = after
            .find("](")
            .and_then(|mid| after[mid + 2..].find(')').map(|end| mid + 2 + end + 1))
        {
            scan = &after[close..];
        } else {
            no_images.push_str("[Image #");
            scan = &after["[Image #".len()..];
        }
    }
    no_images.push_str(scan);
    let visible = visible_markdown_text(&no_images);
    let collapsed = visible
        .split_whitespace()
        .filter(|word| !word.starts_with("http://") && !word.starts_with("https://"))
        .collect::<Vec<_>>()
        .join(" ");
    collapsed.trim().to_string()
}

/// Extracts a short subject from a work item created during this turn that overlaps `user_question`.
fn subject_from_turn_items(
    items: &[super::work::WorkItem],
    turn_started: &str,
    user_question: &str,
) -> Option<String> {
    if turn_started.is_empty() {
        return None;
    }
    let q_words = meaningful_words(user_question);
    let candidates: Vec<&super::work::WorkItem> = items
        .iter()
        .filter(|item| item.dropped_at.is_none() && item.created_at.as_str() >= turn_started)
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let chosen = candidates
        .iter()
        .copied()
        .max_by_key(|item| {
            let t_words = meaningful_words(&item.title);
            t_words.iter().filter(|w| q_words.contains(*w)).count()
        })
        .filter(|item| {
            let overlap = meaningful_words(&item.title)
                .iter()
                .filter(|w| q_words.contains(*w))
                .count();
            overlap > 0 || candidates.len() == 1
        })?;
    clean_subject_phrase(&chosen.title, 36)
}

/// Derives a concise plain-English subject (<= 36 chars) directly from the user's message so an
/// auto-filed card title always names what it is replying to.
fn derive_subject_from_user_question(user_question: &str) -> Option<String> {
    let mut text = user_question.trim();
    if text.is_empty() {
        return None;
    }
    // Strip trailing opinion/page asks so the subject focuses on the topic itself.
    let lower = text.to_ascii_lowercase();
    for tail in [
        "what u think",
        "what do you think",
        "what do u think",
        "wdyt",
        "thoughts?",
        "live page pls",
        "live page please",
        "give me live page",
        "gimme live page",
        "pls fix",
        "please fix",
    ] {
        if let Some(pos) = lower.find(tail) {
            if pos >= 10 {
                text = text[..pos].trim();
                break;
            }
        }
    }
    // Iteratively peel conversational/request lead-ins off the front.
    const LEAD_INS: &[&str] = &[
        "yo ",
        "hey ",
        "hi ",
        "fam ",
        "homie ",
        "please ",
        "pls ",
        "plz ",
        "can you ",
        "can u ",
        "could you ",
        "could u ",
        "would you ",
        "i wanna ",
        "i want a ",
        "i want to ",
        "i want ",
        "give me a ",
        "give me ",
        "gimme a ",
        "gimme ",
        "make me a ",
        "make me ",
        "show me ",
        "tell me ",
        "reply about ",
        "answer about ",
        "a live page ",
        "live page ",
        "with lots of options ",
        "with a lot of options ",
        "with options ",
        "options on how to ",
        "options for ",
        "options on ",
        "on how to ",
        "about how to ",
        "about ",
        "regarding ",
        "on ",
    ];
    loop {
        let trimmed = text.trim_start_matches([',', '.', ':', ';', '-', ' ']);
        let low = trimmed.to_ascii_lowercase();
        if let Some(prefix) = LEAD_INS.iter().find(|p| low.starts_with(*p)) {
            let next = trimmed[prefix.len()..].trim();
            if !next.is_empty() {
                text = next;
                continue;
            }
        }
        text = trimmed;
        break;
    }
    // Cut at the first sentence/clause boundary if the topic already has enough words.
    for sep in ["? ", ". ", "! ", " until ", " then ", " because "] {
        let low = text.to_ascii_lowercase();
        if let Some(pos) = low.find(sep) {
            if pos >= 12 {
                text = text[..pos].trim();
            }
        }
    }
    clean_subject_phrase(text, 36)
}

fn clean_subject_phrase(raw: &str, max_chars: usize) -> Option<String> {
    let mut cleaned = raw
        .trim()
        .trim_matches(['"', '\'', '(', ')', '[', ']'])
        .to_string();
    // Strip trailing parenthetical metadata like "(Live page)" or "(#2069)".
    if let Some(pos) = cleaned.rfind(" (") {
        if cleaned.ends_with(')') && pos >= 8 {
            cleaned.truncate(pos);
        }
    }
    // Flatten inner ": " so the combined "<subject>: <takeaway>" keeps a single colon.
    cleaned = cleaned.replace(": ", " - ");
    let trimmed = trim_phrase_cleanly(&cleaned, max_chars, false);
    let trimmed = trimmed
        .trim_end_matches(['.', ':', ',', ';', '?', '!', '-'])
        .trim();
    if trimmed.chars().count() < 4
        || crate::visual_pages::generic_title_refusal(trimmed).is_some()
        || crate::visual_pages::internal_id_title_refusal(trimmed).is_some()
    {
        return None;
    }
    let mut chars = trimmed.chars();
    let first = chars.next()?;
    let capitalized = format!("{}{}", first.to_uppercase(), chars.as_str());
    Some(capitalized)
}

fn meaningful_words(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_ascii_lowercase())
        .filter(|w| w.len() >= 3 && !is_dangling_title_word(w))
        .collect()
}

fn is_dangling_title_word(word: &str) -> bool {
    matches!(
        word.to_ascii_lowercase().as_str(),
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "nor"
            | "but"
            | "so"
            | "yet"
            | "for"
            | "of"
            | "to"
            | "in"
            | "on"
            | "at"
            | "by"
            | "with"
            | "from"
            | "into"
            | "onto"
            | "about"
            | "over"
            | "under"
            | "between"
            | "through"
            | "when"
            | "while"
            | "where"
            | "that"
            | "which"
            | "who"
            | "whom"
            | "whose"
            | "what"
            | "if"
            | "as"
            | "because"
            | "since"
            | "until"
            | "unless"
            | "although"
            | "though"
            | "than"
            | "then"
            | "this"
            | "these"
            | "those"
            | "its"
            | "my"
            | "your"
            | "our"
            | "their"
            | "is"
            | "are"
            | "was"
            | "were"
            | "be"
            | "been"
            | "being"
            | "has"
            | "have"
            | "had"
            | "do"
            | "does"
            | "did"
            | "will"
            | "would"
            | "can"
            | "could"
            | "should"
            | "may"
            | "might"
            | "not"
            | "no"
            | "very"
            | "just"
            | "also"
            | "like"
            | "really"
            | "pls"
            | "please"
    )
}

/// Trims `text` to at most `max_chars` without ever cutting mid-word or ending on a dangling
/// conjunction/preposition/article like "when", "the", or "with". Appends `…` when `ellipsis` is
/// true and text was shortened.
fn trim_phrase_cleanly(text: &str, max_chars: usize, ellipsis: bool) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max_chars {
        return normalized;
    }
    let budget = if ellipsis {
        max_chars.saturating_sub(1)
    } else {
        max_chars
    };
    let mut words: Vec<&str> = Vec::new();
    let mut len = 0usize;
    for word in normalized.split_whitespace() {
        let wlen = word.chars().count();
        let next = if words.is_empty() {
            wlen
        } else {
            len + 1 + wlen
        };
        if next > budget {
            break;
        }
        words.push(word);
        len = next;
    }
    if words.is_empty() {
        let clipped: String = normalized.chars().take(budget).collect();
        return if ellipsis {
            format!("{clipped}\u{2026}")
        } else {
            clipped
        };
    }
    // Prefer a natural clause break (comma, semicolon, colon) if one lands in the back half.
    let joined = words.join(" ");
    let mut candidate = joined.clone();
    for sep in ["; ", ": ", ", "] {
        if let Some(pos) = joined.rfind(sep) {
            let prefix = joined[..pos].trim();
            if prefix.chars().count() >= (budget * 45) / 100 && prefix.chars().count() >= 12 {
                candidate = prefix.to_string();
                break;
            }
        }
    }
    // Strip dangling stop-words from the end so titles never end on "... move when".
    let mut final_words: Vec<&str> = candidate.split_whitespace().collect();
    while final_words.len() > 2 {
        let last_clean = final_words
            .last()
            .copied()
            .unwrap_or_default()
            .trim_matches(|c: char| !c.is_alphanumeric());
        if is_dangling_title_word(last_clean) {
            final_words.pop();
        } else {
            break;
        }
    }
    let out = final_words
        .join(" ")
        .trim_end_matches([',', ';', ':', '-', ' '])
        .to_string();
    if ellipsis && out.chars().count() < normalized.chars().count() {
        format!("{out}\u{2026}")
    } else {
        out
    }
}

fn is_conversational_prefix(prefix: &str) -> bool {
    let low = prefix.trim().to_ascii_lowercase();
    const OPENERS: &[&str] = &[
        "i like",
        "i think",
        "i agree",
        "i don't",
        "i dont",
        "i would",
        "i'd",
        "i remember",
        "i've",
        "i have",
        "i am",
        "i'm",
        "yes",
        "no",
        "sure",
        "good",
        "great",
        "fair",
        "right",
        "agreed",
        "honestly",
        "actually",
        "basically",
        "in short",
        "short answer",
        "to answer",
        "here's",
        "here is",
        "that's",
        "that is",
        "this is",
        "it's",
        "it is",
        "my pick",
        "my take",
        "with one",
        "one condition",
        "note",
        "update",
        "summary",
        "answer",
        "status",
        "done",
        "ok",
        "okay",
    ];
    OPENERS.iter().any(|opener| {
        low == *opener
            || low.starts_with(&format!("{opener} "))
            || low.starts_with(&format!("{opener},"))
    })
}

/// Derives a self-contained plain-English title (<= 84 chars) from a heading-less v2 coordinator
/// answer, prefixing the subject the user asked about when the reply does not already name it, and
/// never slicing mid-sentence onto a dangling word.
fn derive_v2_answer_card_title(
    reply: &str,
    session_title: &str,
    context: &AutoAnswerContext,
) -> Option<String> {
    const MAX_TITLE_CHARS: usize = 84;
    let cleaned = strip_v2_echo_footer(reply);
    let first = cleaned
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("```"))?;
    let plain = visible_markdown_text(first)
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .replace("**", "")
        .replace('`', "");
    let sentence = [". ", "! ", "? "]
        .iter()
        .filter_map(|sep| plain.find(sep).map(|idx| (idx, *sep)))
        .min_by_key(|(idx, _)| *idx)
        .map(|(idx, sep)| {
            if sep == "? " {
                &plain[..=idx]
            } else {
                &plain[..idx]
            }
        })
        .unwrap_or(plain.as_str())
        .trim()
        .trim_end_matches(['.', ':']);

    let explicit_subject = sentence.split_once(": ").and_then(|(head, rest)| {
        let head = head.trim();
        let rest = rest.trim();
        let hlen = head.chars().count();
        if (3..=48).contains(&hlen)
            && !rest.is_empty()
            && !head.contains('?')
            && !is_conversational_prefix(head)
        {
            Some((head.to_string(), rest.to_string()))
        } else {
            None
        }
    });

    let title = if let Some((head, rest)) = explicit_subject {
        let budget = MAX_TITLE_CHARS.saturating_sub(head.chars().count() + 2);
        if budget >= 14 {
            let takeaway = trim_phrase_cleanly(&rest, budget, true);
            format!("{head}: {takeaway}")
        } else {
            trim_phrase_cleanly(sentence, MAX_TITLE_CHARS, true)
        }
    } else if let Some(subject) = context.subject.as_deref() {
        // Avoid duplicating the subject if the opening sentence already names it.
        let subj_words = meaningful_words(subject);
        let sent_words = meaningful_words(sentence);
        let already_named = !subj_words.is_empty()
            && subj_words
                .iter()
                .filter(|w| sent_words.contains(*w))
                .count()
                >= subj_words.len().min(2);
        if already_named {
            trim_phrase_cleanly(sentence, MAX_TITLE_CHARS, true)
        } else {
            let budget = MAX_TITLE_CHARS.saturating_sub(subject.chars().count() + 2);
            if budget >= 16 {
                let takeaway = trim_phrase_cleanly(sentence, budget, true);
                format!("{subject}: {takeaway}")
            } else {
                trim_phrase_cleanly(sentence, MAX_TITLE_CHARS, true)
            }
        }
    } else {
        trim_phrase_cleanly(sentence, MAX_TITLE_CHARS, true)
    };

    let title = title.trim().to_string();
    if title.chars().count() < 8
        || title.eq_ignore_ascii_case(session_title.trim())
        || crate::visual_pages::generic_title_refusal(&title).is_some()
        || crate::visual_pages::internal_id_title_refusal(&title).is_some()
    {
        return None;
    }
    Some(title)
}

/// Formats an auto-filed answer card body: prepends a concise `> **You asked:** …` quote when the
/// user prompt is available, and removes an opening line that duplicates the title verbatim.
fn format_v2_answer_card_body(body: &str, card_title: &str, context: &AutoAnswerContext) -> String {
    let normalize = |text: &str| {
        visible_markdown_text(text)
            .trim()
            .trim_start_matches(['#', '-', '*', '>', ' '])
            .replace("**", "")
            .replace('`', "")
            .trim_end_matches(['.', ':', '\u{2026}'])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase()
    };
    let title_norm = normalize(card_title);
    let takeaway_norm = card_title
        .split_once(": ")
        .map(|(_, rest)| normalize(rest))
        .unwrap_or_default();

    let lines: Vec<&str> = body.lines().collect();
    let title_truncated = card_title.ends_with('\u{2026}');
    let trimmed_body = if let Some(first_idx) = lines.iter().position(|l| !l.trim().is_empty()) {
        let first_line = lines[first_idx].trim();
        let first_norm = normalize(first_line);
        let has_more = lines[first_idx + 1..].iter().any(|l| !l.trim().is_empty());
        let matches_title = |norm: &str| {
            !norm.is_empty()
                && (norm == title_norm || (!takeaway_norm.is_empty() && norm == takeaway_norm))
        };
        if has_more && !title_truncated && matches_title(&first_norm) {
            lines[first_idx + 1..].join("\n").trim().to_string()
        } else if !title_truncated
            && !first_line.starts_with(['-', '*', '>', '`', '#'])
            && !first_line
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
        {
            // Also drop a repeated opening sentence inside a single paragraph so the card body
            // does not immediately echo its own title verbatim.
            let split = [". ", "! ", "? "]
                .iter()
                .filter_map(|sep| first_line.find(sep).map(|idx| (idx, *sep)))
                .min_by_key(|(idx, _)| *idx)
                .map(|(idx, sep)| {
                    let head = if sep == "? " {
                        &first_line[..=idx]
                    } else {
                        &first_line[..idx]
                    };
                    let rest = first_line[idx + sep.len()..].trim();
                    (head, rest)
                });
            if let Some((head, rest)) = split {
                let balanced =
                    head.matches("**").count() % 2 == 0 && head.matches('`').count() % 2 == 0;
                if balanced && matches_title(&normalize(head)) && (!rest.is_empty() || has_more) {
                    let mut rebuilt = Vec::new();
                    if !rest.is_empty() {
                        rebuilt.push(rest);
                    }
                    rebuilt.extend_from_slice(&lines[first_idx + 1..]);
                    rebuilt.join("\n").trim().to_string()
                } else {
                    body.trim().to_string()
                }
            } else {
                body.trim().to_string()
            }
        } else {
            body.trim().to_string()
        }
    } else {
        body.trim().to_string()
    };

    if context.user_question.is_empty() {
        trimmed_body
    } else {
        let asked = trim_phrase_cleanly(&context.user_question, 160, true);
        format!("> **You asked:** {asked}\n\n{trimmed_body}")
    }
}

/// Characters of an automatic answer that go in the card's body, and again in its collapsed
/// Details: under the 3,800 each holds, with room for the picture markup it escapes.
const V2_ANSWER_CARD_PART_CHARS: usize = 3_600;

/// Splits an automatic answer into the card's body and its collapsed Details at line breaks, so a
/// long answer is not cut off silently: what fits in neither ends with a line saying the rest is in
/// the chat, where the whole reply stays.
fn split_v2_answer_for_card(body: &str) -> (String, String) {
    fn take_lines(text: &str, budget: usize) -> (String, &str) {
        if text.chars().count() <= budget {
            return (text.trim().to_string(), "");
        }
        let cut = text
            .char_indices()
            .nth(budget)
            .map_or(text.len(), |(at, _)| at);
        let at = text[..cut].rfind('\n').filter(|at| *at > 0).unwrap_or(cut);
        (text[..at].trim_end().to_string(), text[at..].trim_start())
    }
    let (detail, rest) = take_lines(body, V2_ANSWER_CARD_PART_CHARS);
    if rest.is_empty() {
        return (detail, String::new());
    }
    let note = "The rest of this answer is in the chat.";
    let (mut details, left) = take_lines(rest, V2_ANSWER_CARD_PART_CHARS - note.len() - 2);
    if !left.is_empty() {
        details.push_str("\n\n");
        details.push_str(note);
    }
    (detail, details)
}

/// Strips a trailing `Needs you:` echo footer before storing an auto-filed answer card.
///
/// Only a footer at the end counts: the last `Needs you:` line outside fenced code, followed by
/// nothing but its own list items, so an example inside a code block or a `Needs you:` section in
/// the middle of an answer stays in the card.
fn strip_v2_echo_footer(reply: &str) -> String {
    let lines: Vec<&str> = reply.lines().collect();
    let mut in_fence = false;
    let mut footer_at = None;
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            continue;
        }
        let lower = trimmed
            .trim_start_matches(['#', '*', ' '])
            .to_ascii_lowercase();
        if lower.starts_with("needs you:") || lower.starts_with("needs you**") {
            footer_at = Some(at);
        }
    }
    let is_footer_line = |line: &&str| {
        let trimmed = line.trim();
        trimmed.is_empty()
            || line.starts_with([' ', '\t'])
            || trimmed.starts_with(['-', '*', '+'])
            || trimmed.split_once(". ").is_some_and(|(number, _)| {
                !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
            })
    };
    match footer_at {
        Some(at) if lines[at + 1..].iter().all(is_footer_line) => {
            lines[..at].join("\n").trim().to_string()
        }
        _ => reply.trim().to_string(),
    }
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
    let path = crate::session_chat::resolve_session_chat_transcript_path(
        agent,
        read_runtime_text(session, "agentSessionId").as_deref(),
        read_runtime_text(session, "agentSessionPath").as_deref(),
    )?;
    let page =
        crate::session_chat::read_session_chat_tail_page(agent, &path, TRANSCRIPT_TAIL_LIMIT, None)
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
/// (server/src/server/coordinator_runtime.rs).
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
    for (title, detail) in suggestion_cards(reply).into_iter().take(5) {
        let _ = crate::session_needs_you::add_auto_status_note(
            state,
            db,
            repository,
            project_id,
            session_id,
            &title,
            &detail,
            "",
            "suggestion",
            "",
        );
    }
}

/// One top-level bullet of a `💡` section: its bold-free lead (before `: `), the rest, and the
/// bullet as written.
struct SuggestionBullet {
    lead: String,
    rest: String,
    written: String,
}

/// The cards a reply's `💡` sections make, as `(title, detail)`: one card per section.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User, of a coordinator's four-step answer under a `💡 Best way to try Coordinator v2 here` heading that became four Inbox cards: "wtf is this why answering like this in 4 suggestion pieces are u serious? why not 1 with 4 steps maybe?". A section with one bullet keeps its own card (`Suggestion: <lead>`, the rest as its detail). A section with several makes one card titled from the heading's own words (`Suggestion: Best way to try Coordinator v2 here`), or, when the heading only says "Suggestion(s)", from the first bullet's lead plus "and N more"; its detail lists every bullet in order, so Do it, Reply and Not now act on the whole card. Supersedes one card per bullet.
/// SEE-ALSO: the `💡` lines in playbook.md and playbook_v1.md (an answer to the user's own question never goes under `💡`).
fn suggestion_cards(reply: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, Vec<SuggestionBullet>)> = Vec::new();
    let mut in_section = false;
    let mut fenced = false;
    for raw in reply.lines() {
        let trimmed = raw.trim();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let unheaded = trimmed.trim_start_matches('#').trim_start();
        if let Some(heading) = unheaded.strip_prefix('💡') {
            in_section = true;
            sections.push((suggestion_heading(heading), Vec::new()));
            continue;
        }
        if !in_section {
            continue;
        }
        if trimmed.starts_with('#')
            || trimmed.starts_with(['✅', '🚀', '📣', '🛫', '🔄', '📦', '🧪', '⚠', '🛑', '❓'])
        {
            in_section = false;
            continue;
        }
        let bullet = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .map(str::trim);
        let Some(bullet) =
            bullet.filter(|b| !b.is_empty() && raw.len() - raw.trim_start().len() < 2)
        else {
            continue;
        };
        let clean = bullet.replace("**", "");
        let (lead, rest) = match clean.split_once(": ") {
            Some((head, rest)) if !head.is_empty() && head.chars().count() <= 96 => {
                (head.trim(), rest.trim())
            }
            _ => (clean.as_str(), ""),
        };
        let lead = lead
            .strip_prefix("Suggestion:")
            .or_else(|| lead.strip_prefix("suggestion:"))
            .map(str::trim)
            .unwrap_or(lead);
        if let Some((_, bullets)) = sections.last_mut() {
            bullets.push(SuggestionBullet {
                lead: lead.to_string(),
                rest: rest.to_string(),
                written: bullet.to_string(),
            });
        }
    }
    sections
        .into_iter()
        .filter_map(|(heading, bullets)| match bullets.as_slice() {
            [] => None,
            [one] => Some((
                format!("Suggestion: {}", one.lead),
                if one.rest.is_empty() {
                    one.written.clone()
                } else {
                    one.rest.clone()
                },
            )),
            [first, others @ ..] => {
                let title = if heading.is_empty() {
                    format!("Suggestion: {} and {} more", first.lead, others.len())
                } else {
                    format!("Suggestion: {heading}")
                };
                let detail = bullets
                    .iter()
                    .map(|bullet| {
                        if bullet.rest.is_empty() {
                            format!("- {}", bullet.lead)
                        } else {
                            format!("- **{}:** {}", bullet.lead, bullet.rest)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                Some((title, detail))
            }
        })
        .collect()
}

/// A `💡` heading's own words (`Best way to try Coordinator v2 here`), or empty when it only says
/// "Suggestion(s)".
fn suggestion_heading(heading: &str) -> String {
    let words = heading
        .replace("**", "")
        .trim()
        .trim_start_matches('\u{fe0f}')
        .trim()
        .trim_end_matches(':')
        .trim()
        .to_string();
    match words.to_ascii_lowercase().as_str() {
        "" | "suggestion" | "suggestions" => String::new(),
        _ => words,
    }
}
