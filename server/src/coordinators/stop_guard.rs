//! Stop-hook guard and plain-report fallback for long replies in chat (Q642, "B. Stop check
//! before finishing + fallback", coordinators and their threads only).
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User (live-page-guards Q642):
//! - For agents with a blocking Stop hook (Claude, OpenClaude, Codex): before a coordinator or
//!   thread finishes a turn with a reply over a few lines and no Live page, block the Stop (at
//!   most once per turn, never looping) with a note telling it to put the report on a Live page.
//! - For agents without a blocking Stop hook (or when hooks are off / hook-free, or if a blocked
//!   turn still ends long): Ghostex turns the long reply into a plain v2 report Live page itself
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

/// Prose character threshold (outside fenced code blocks) that counts as a long text wall even
/// when written in fewer paragraphs.
pub(crate) const LONG_REPLY_CHARS: usize = 600;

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

/// Checks whether a coordinator or thread reply is long with no Live page attached.
fn check_long_reply_without_page(ctx: &StopCheckContext<'_>) -> Option<String> {
    if !is_long_reply_without_page(ctx.reply, ctx.role) {
        return None;
    }
    let lines = prose_line_count(&without_code(ctx.reply));
    Some(match ctx.role {
        StopRole::Coordinator => format!(
            "Your reply is long ({lines} lines) with no Live page. Build a page from your items with `ghostex coordinator item page` (or write one and run `ghostex show <file.html>`), then reply with its ```visual block and a 1-2 line summary."
        ),
        StopRole::Thread => format!(
            "Your reply is long ({lines} lines) with no Live page. Put long reports, findings, or comparisons in a Live page HTML file (checked with `ghostex visual check <file.html>`) and report its full file path in a short handover reply so your coordinator can publish it."
        ),
    })
}

/// Fallback (Option C) for agents without a blocking Stop hook (or when hooks are off / a blocked
/// turn still finishes with a long reply): turns the finished long reply into a plain v2 report
/// Live page and publishes it into the session's Inbox (`awaitsSeen: true`).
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
    if !is_long_reply_without_page(&reply, role) {
        return;
    }
    // If this session already published a page during this turn (even if unpasted), do not wrap
    // its reply into a second duplicate report page.
    if published_page_this_turn(state, &db, project_id, session_id, &session) {
        record_converted_identity(&db, project_id, session_id, &identity);
        return;
    }

    let session_title = session
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .unwrap_or("Coordinator");
    let title = derive_report_title(&reply, session_title);
    let raw_html = build_plain_report_html(&title, session_title, &reply);
    let Ok(prepared) = crate::visual_pages::prepare_page(&raw_html, Path::new("/")) else {
        return;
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
        &prepared.html,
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

/// Whether `reply` is a long text wall (over a few lines, over `LONG_REPLY_CHARS` prose chars, or
/// containing a multi-row Markdown table) with no Live page or question form attached.
pub(crate) fn is_long_reply_without_page(reply: &str, role: StopRole) -> bool {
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
    if prose_line_count(trimmed) > LONG_REPLY_LINES || trimmed.chars().count() > LONG_REPLY_CHARS {
        return true;
    }
    has_markdown_table(trimmed)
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

/// Derives a specific, non-generic title for an auto-converted report page from the reply's first
/// meaningful heading or line, prefixed with `session_title` when needed.
fn derive_report_title(reply: &str, session_title: &str) -> String {
    let prose = without_code(reply);
    let mut heading_candidate: Option<String> = None;
    let mut line_candidate: Option<String> = None;

    for raw in prose.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('#') {
            let cleaned = clean_title_line(trimmed.trim_start_matches('#'));
            if is_usable_title_snippet(&cleaned) && heading_candidate.is_none() {
                heading_candidate = Some(cleaned);
                break;
            }
            continue;
        }
        // Skip pure marked handover section labels like "✅ **Done:**".
        let cleaned = clean_title_line(trimmed);
        if is_handover_section_label(&cleaned) {
            continue;
        }
        if is_usable_title_snippet(&cleaned) && line_candidate.is_none() {
            line_candidate = Some(cleaned);
        }
    }

    let snippet = heading_candidate.or(line_candidate);
    let candidate = match snippet {
        Some(text) if crate::visual_pages::generic_title_refusal(&text).is_none() => text,
        Some(text) => format!("{session_title}: {text}"),
        None => format!("{session_title} update"),
    };
    let clipped = clip_title(&candidate, 72);
    if crate::visual_pages::generic_title_refusal(&clipped).is_none() {
        clipped
    } else {
        format!("{session_title} reply summary")
    }
}

fn clean_title_line(raw: &str) -> String {
    let mut text = raw
        .trim()
        .trim_start_matches(|c: char| !c.is_alphanumeric() && c != '`')
        .trim()
        .to_string();
    // Strip markdown links `[label](url)` -> `label`.
    while let Some(open) = text.find('[') {
        let Some(mid) = text[open..].find("](").map(|p| open + p) else {
            break;
        };
        let Some(close) = text[mid + 2..].find(')').map(|p| mid + 2 + p) else {
            break;
        };
        let label = text[open + 1..mid].to_string();
        text.replace_range(open..=close, &label);
    }
    text = text.replace("**", "").replace("__", "").replace('`', "");
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches([':', '.', ';'])
        .trim()
        .to_string()
}

fn is_handover_section_label(cleaned: &str) -> bool {
    matches!(
        cleaned.to_ascii_lowercase().as_str(),
        "done"
            | "shipped"
            | "comms"
            | "kicked off"
            | "in progress"
            | "parked"
            | "held for release"
            | "untested"
            | "read this"
            | "blocked"
            | "suggestions"
            | "needs you"
            | "caveats"
            | "open questions"
    )
}

fn is_usable_title_snippet(cleaned: &str) -> bool {
    cleaned.chars().count() >= 6 && !is_handover_section_label(cleaned)
}

fn clip_title(text: &str, max_chars: usize) -> String {
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_string();
    }
    let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    let trimmed = cut
        .rsplit_once(' ')
        .map(|(head, _)| head)
        .unwrap_or(&cut)
        .trim_end_matches([':', ',', ';', '-']);
    format!("{trimmed}…")
}

/// Renders a plain Markdown reply into a clean v2 `<gx-page>` report page.
fn build_plain_report_html(title: &str, eyebrow: &str, markdown_reply: &str) -> String {
    let options = markdown::Options::gfm();
    let body_html = markdown::to_html_with_options(markdown_reply, &options)
        .unwrap_or_else(|_| format!("<p>{}</p>", escape_html(markdown_reply)));
    format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<meta name=\"ghostex-page\" content=\"v2\">\n<title>{title}</title>\n</head>\n<body>\n<gx-page>\n  <header>\n    <span class=\"gx-eyebrow\">{eyebrow}</span>\n    <h1>{title}</h1>\n  </header>\n  <div class=\"gx-card\">\n{body_html}\n  </div>\n</gx-page>\n</body>\n</html>\n",
        title = escape_html(title),
        eyebrow = escape_html(eyebrow),
    )
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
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
    let messages = match crate::session_chat::read_session_chat_tail_page(
        agent,
        &path,
        TRANSCRIPT_TAIL_LIMIT,
        None,
    )
    .ok()?
    {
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

fn published_page_this_turn(
    state: &AppState,
    db: &Connection,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> bool {
    let ids =
        crate::session_chat_open_questions::read_published_page_ids(db, project_id, session_id);
    if ids.is_empty() {
        return false;
    }
    let now_ms = chrono::Utc::now().timestamp_millis();
    let floor_ms = session
        .pointer("/runtimeSettings/workingStartedAt")
        .and_then(Value::as_str)
        .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
        .map(|at| at.timestamp_millis())
        .unwrap_or_else(|| now_ms.saturating_sub(RECENT_PUBLISH_WINDOW_MS));
    ids.iter().rev().take(10).any(|id| {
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
