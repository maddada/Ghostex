//! Experimental Fresh-Chat Rollover for Coordinator v2 sessions.
//!
//! CDXC:Coordinators 2026-12-13 DECISION:
//! On "Coordinator v2 compaction: worth fixing, and how?" (page `9b9ee1c60dd1edbfe9caf66a05560958`,
//! Q1117), the user chose to keep today's compaction as the default and ship Clean Fresh-Chat
//! Rollover as an experimental toggle (off by default) in the Coordinator Control Panel with a
//! hoverable info icon:
//! "let's implement A as a experimental toggle in the control panel of the coordinator with
//! explanation under i icon that u can hover on / i want to test it later so implement and keep it
//! there / we need to test this well / keep current behavior for now as default tho".
//!
//! When enabled on a Coordinator v2 session (Native Claude or Native Codex), hitting the
//! compaction threshold starts a fresh backend conversation on the same Ghostex session (reusing
//! Native `/clear`), stitches the previous transcript above a quiet divider line for unbroken
//! scroll-back on desktop, web, and 11.2.1+ phones (`session_chat_fork_stitch.rs`), and seeds the
//! fresh conversation with a hidden `<ghostex-system>` handover packet carrying the coordinator's
//! role, goal, standing instructions, memory, live SQLite work summary, and the user's last 15-18
//! genuine messages. Any precondition refusal or failure before the backend thread switches falls
//! back cleanly to standard `/compact`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::records::{read_coordinator, SessionKey};
use crate::domain::DomainRepository;
use crate::logging::{DiagnosticLogScenario, GxserverLogInput, LogLevel};
use crate::paths::GxserverPaths;
use crate::server::AppState;
use crate::session_chat::{
    resolve_session_chat_transcript_agent, resolve_session_chat_transcript_path, SessionChatBlock,
    SessionChatMessage, SessionChatRole, SessionChatTailPage, SessionChatTranscriptAgent,
};
use crate::session_chat_fork_stitch::read_session_chat_tail_page_stitched;

/// Quiet divider line rendered between the old transcript and the fresh conversation after a
/// Fresh-Chat Rollover.
pub const ROLLOVER_DIVIDER_TEXT: &str = "Fresh-chat rollover · earlier chat kept above";

/// Maximum chained rollovers followed when stitching older chat history above a fresh transcript.
pub const ROLLOVER_CHAIN_LIMIT: usize = 20;

const ROLLOVER_TAIL_SCAN_LIMIT: usize = 260;
const MAX_USER_MESSAGES: usize = 18;
const MAX_USER_MESSAGE_CHARS: usize = 700;
const MAX_USER_HISTORY_CHARS: usize = 10_000;
const MAX_ASSISTANT_REPLIES: usize = 2;
const MAX_ASSISTANT_REPLY_CHARS: usize = 400;
const MAX_STANDING_SECTION_CHARS: usize = 2_400;
const CLAUDE_CLEAR_WAIT_MS: u64 = 15_000;
const CLAUDE_CLEAR_POLL_MS: u64 = 250;

/// One persisted hop from a fresh rolled-over transcript back to the transcript it replaced.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RolloverHop {
    pub prev_path: String,
    pub prev_end_offset: u64,
    pub prev_session_id: String,
    pub created_at_ms: i64,
}

#[derive(Default)]
struct RolloverRegistry {
    loaded_file: Option<(PathBuf, Option<SystemTime>)>,
    hops: HashMap<String, RolloverHop>,
}

fn registry() -> &'static Mutex<RolloverRegistry> {
    static REGISTRY: OnceLock<Mutex<RolloverRegistry>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(RolloverRegistry::default()))
}

fn registry_path(paths: &GxserverPaths) -> PathBuf {
    paths
        .app_data_dir
        .join("coordinator-rollovers")
        .join("hops.json")
}

fn canonical_key(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .into_owned()
}

fn raw_key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn load_hops_from_disk(path: &Path) -> HashMap<String, RolloverHop> {
    let Ok(raw) = fs::read_to_string(path) else {
        return HashMap::new();
    };
    serde_json::from_str::<HashMap<String, RolloverHop>>(&raw).unwrap_or_default()
}

fn refresh_registry_if_needed(reg: &mut RolloverRegistry, file_path: &Path) {
    let mtime = fs::metadata(file_path).ok().and_then(|m| m.modified().ok());
    let needs_load = match &reg.loaded_file {
        Some((loaded_path, loaded_mtime)) => loaded_path != file_path || *loaded_mtime != mtime,
        None => true,
    };
    if needs_load {
        let on_disk = load_hops_from_disk(file_path);
        if reg
            .loaded_file
            .as_ref()
            .is_some_and(|(loaded_path, _)| loaded_path != file_path)
        {
            reg.hops = on_disk;
        } else {
            for (k, v) in on_disk {
                reg.hops.entry(k).or_insert(v);
            }
        }
        reg.loaded_file = Some((file_path.to_path_buf(), mtime));
    }
}

/// Persists a rollover lineage link (`new_path -> hop.prev_path`) to disk and in-memory cache so
/// every chat read and stream snapshot stitches earlier history seamlessly across restarts.
pub fn record_rollover_hop(
    paths: &GxserverPaths,
    new_path: &Path,
    hop: RolloverHop,
) -> Result<(), String> {
    let file_path = registry_path(paths);
    if let Some(parent) = file_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create rollover dir failed: {e}"))?;
    }
    let key = canonical_key(new_path);
    let raw = raw_key(new_path);
    let serialized = {
        let mut reg = registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        refresh_registry_if_needed(&mut reg, &file_path);
        reg.hops.insert(key.clone(), hop.clone());
        if raw != key {
            reg.hops.insert(raw, hop);
        }
        serde_json::to_string_pretty(&reg.hops)
            .map_err(|e| format!("serialize rollover hops failed: {e}"))?
    };
    let tmp = file_path.with_extension(format!("json.tmp.{}", uuid::Uuid::new_v4()));
    fs::write(&tmp, serialized).map_err(|e| format!("write rollover hops temp failed: {e}"))?;
    fs::rename(&tmp, &file_path).map_err(|e| format!("rename rollover hops failed: {e}"))?;
    let mtime = fs::metadata(&file_path)
        .ok()
        .and_then(|m| m.modified().ok());
    if let Ok(mut reg) = registry().lock() {
        reg.loaded_file = Some((file_path, mtime));
    }
    Ok(())
}

/// Follows persisted rollover hops backward from `file_path` (newest ancestor first), bounded by
/// [`ROLLOVER_CHAIN_LIMIT`] and guarded against cycles.
pub fn lookup_rollover_chain(file_path: &Path) -> Vec<RolloverHop> {
    let paths = crate::paths::get_gxserver_paths(None);
    let reg_file = registry_path(&paths);
    let hops_snapshot = {
        let mut reg = registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        refresh_registry_if_needed(&mut reg, &reg_file);
        if reg.hops.is_empty() {
            return Vec::new();
        }
        reg.hops.clone()
    };

    let mut chain = Vec::new();
    let mut visited = HashSet::new();
    let mut current = file_path.to_path_buf();
    for _ in 0..ROLLOVER_CHAIN_LIMIT {
        let canon = canonical_key(&current);
        let raw = raw_key(&current);
        if !visited.insert(canon.clone()) {
            break;
        }
        let Some(hop) = hops_snapshot
            .get(&canon)
            .or_else(|| hops_snapshot.get(&raw))
            .cloned()
        else {
            break;
        };
        let next = PathBuf::from(&hop.prev_path);
        if hop.prev_path.trim().is_empty() || visited.contains(&canonical_key(&next)) {
            break;
        }
        chain.push(hop);
        current = next;
    }
    chain
}

fn message_text(message: &SessionChatMessage) -> String {
    let mut parts = Vec::new();
    for block in &message.blocks {
        if let SessionChatBlock::Text { text } = block {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed);
            }
        }
    }
    parts.join("\n")
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(3)).collect();
    if let Some(space) = out.rfind(char::is_whitespace) {
        if space > max_chars / 2 {
            out.truncate(space);
        }
    }
    format!("{}...", out.trim_end())
}

fn is_worker_or_agent_message(text: &str) -> bool {
    let opener = super::AGENT_MESSAGE_OPENER;
    text.starts_with(opener)
        || text.lines().any(|line| line.trim() == opener)
        || text.starts_with("Ghostex batched ")
}

fn is_bare_ack(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_end_matches(['.', '!'])
        .trim()
        .to_ascii_lowercase();
    matches!(normalized.as_str(), "" | "ok" | "okay" | "noted" | "got it")
}

/// Extracted recent genuine user messages and brief assistant replies carried across a rollover.
#[derive(Clone, Debug, Default)]
pub struct ExtractedRolloverContext {
    pub user_messages: Vec<String>,
    pub assistant_replies: Vec<String>,
}

/// Extracts the last `MAX_USER_MESSAGES` genuine user messages (stripping `<ghostex-system>`
/// notes, slash commands, and worker reports) plus the last `MAX_ASSISTANT_REPLIES` brief
/// assistant replies from `transcript_path`.
pub fn extract_recent_conversation(
    agent: SessionChatTranscriptAgent,
    transcript_path: &Path,
) -> ExtractedRolloverContext {
    let Ok(stitched) = read_session_chat_tail_page_stitched(
        agent,
        transcript_path,
        ROLLOVER_TAIL_SCAN_LIMIT,
        None,
    ) else {
        return ExtractedRolloverContext::default();
    };
    let SessionChatTailPage::Page { messages, .. } = stitched.page else {
        return ExtractedRolloverContext::default();
    };

    let mut users_rev = Vec::new();
    let mut user_chars = 0usize;
    let mut replies_rev = Vec::new();

    for msg in messages.iter().rev() {
        match msg.role {
            SessionChatRole::User if users_rev.len() < MAX_USER_MESSAGES => {
                let raw = message_text(msg);
                if raw.is_empty() {
                    continue;
                }
                let cleaned = ghostex_gx_chat_core::transcript::internal_wake::shown_words(&raw);
                let trimmed = cleaned.trim();
                if trimmed.is_empty()
                    || trimmed.starts_with('/')
                    || is_worker_or_agent_message(trimmed)
                {
                    continue;
                }
                let clipped = truncate_chars(trimmed, MAX_USER_MESSAGE_CHARS);
                let len = clipped.chars().count();
                if user_chars + len > MAX_USER_HISTORY_CHARS && !users_rev.is_empty() {
                    break;
                }
                user_chars += len;
                users_rev.push(clipped);
            }
            SessionChatRole::Assistant if replies_rev.len() < MAX_ASSISTANT_REPLIES => {
                let raw = message_text(msg);
                let trimmed = raw.trim();
                if trimmed.is_empty() || is_bare_ack(trimmed) {
                    continue;
                }
                replies_rev.push(truncate_chars(trimmed, MAX_ASSISTANT_REPLY_CHARS));
            }
            _ => {}
        }
        if users_rev.len() >= MAX_USER_MESSAGES && replies_rev.len() >= MAX_ASSISTANT_REPLIES {
            break;
        }
    }

    users_rev.reverse();
    replies_rev.reverse();
    ExtractedRolloverContext {
        user_messages: users_rev,
        assistant_replies: replies_rev,
    }
}

fn neutralize_system_tags(text: &str) -> String {
    text.replace(
        ghostex_gx_chat_core::session::appended_notes::SYSTEM_CLOSE,
        "<\u{200b}/ghostex-system>",
    )
    .replace(
        ghostex_gx_chat_core::session::appended_notes::SYSTEM_OPEN,
        "<\u{200b}ghostex-system>",
    )
}

/// Assembles the compact Fresh-Chat Rollover handover packet (wrapped in `<ghostex-system>` so no
/// chat client draws it as a user bubble). Returns `(wrapped_message, carried_user_message_count)`.
pub fn build_rollover_packet(
    db: &rusqlite::Connection,
    key: &SessionKey,
    agent: SessionChatTranscriptAgent,
    old_transcript_path: Option<&Path>,
) -> (String, usize) {
    let mut sections: Vec<String> = Vec::new();
    sections.push(
        "Fresh-chat rollover (Coordinator v2): Ghostex started a clean backend conversation for this coordinator session so context stays small and fast. The user still sees the full earlier chat above the rollover divider."
            .to_string(),
    );
    sections.push(
        "Coordinator rules: you are a Coordinator v2. Live work items, threads, asks, and Live pages live in Ghostex SQLite (run `ghostex coordinator status` or `ghostex coordinator guide` if you need a refresher). Never run `item list --check` proactively at turn end, never use built-in subagents, and keep replies brief."
            .to_string(),
    );

    if let Ok(Some(record)) = read_coordinator(db, &key.0, &key.1) {
        let mut standing = Vec::new();
        if !record.goal.trim().is_empty() {
            standing.push(format!("Goal: {}", truncate_chars(&record.goal, 600)));
        }
        if !record.instructions.trim().is_empty() {
            standing.push(format!(
                "Standing instructions:\n{}",
                truncate_chars(&record.instructions, MAX_STANDING_SECTION_CHARS)
            ));
        }
        if !record.memory.is_empty() {
            let mem_lines: Vec<String> = record
                .memory
                .iter()
                .take(25)
                .map(|note| format!("- {}", truncate_chars(&note.text, 240)))
                .collect();
            standing.push(format!("Coordinator memory:\n{}", mem_lines.join("\n")));
        }
        if !standing.is_empty() {
            sections.push(standing.join("\n\n"));
        }
    }

    if let Some((summary, _)) = super::work::compaction_summary(db, key) {
        if !summary.trim().is_empty() {
            sections.push(format!(
                "Current coordinator state (from Ghostex):\n{}",
                summary.trim()
            ));
        }
    }

    let extracted = old_transcript_path
        .map(|path| extract_recent_conversation(agent, path))
        .unwrap_or_default();
    let user_count = extracted.user_messages.len();
    if !extracted.user_messages.is_empty() {
        let numbered: Vec<String> = extracted
            .user_messages
            .iter()
            .enumerate()
            .map(|(idx, text)| format!("{}. {}", idx + 1, text))
            .collect();
        sections.push(format!(
            "Recent messages from the user (oldest to newest, for continuity):\n{}",
            numbered.join("\n")
        ));
    }
    if !extracted.assistant_replies.is_empty() {
        let replies: Vec<String> = extracted
            .assistant_replies
            .iter()
            .map(|text| format!("- {text}"))
            .collect();
        sections.push(format!(
            "Your most recent reply to the user:\n{}",
            replies.join("\n")
        ));
    }

    sections.push(
        "Absorb this rollover handover silently and reply with only \"ok\". Do not recap or announce the rollover to the user."
            .to_string(),
    );

    let body = neutralize_system_tags(&sections.join("\n\n"));
    let wrapped = ghostex_gx_chat_core::session::appended_notes::system_message(&[&body])
        .unwrap_or_else(|| format!("<ghostex-system>\n{body}\n</ghostex-system>"));
    (wrapped, user_count)
}

/// Outcome of attempting Fresh-Chat Rollover on a Coordinator v2 session.
pub(crate) enum RolloverOutcome {
    /// Started a fresh backend thread, persisted rollover lineage, and seeded the handover packet.
    Completed,
    /// Failed before changing the backend conversation: caller should fall back to `/compact`.
    FallbackToCompact(String),
    /// Backend conversation already switched to a fresh thread, but delivering the handover packet
    /// failed: do NOT run `/compact` on the empty thread; deliver `compaction_summary` next turn.
    ClearedSeedFailed(String),
}

fn read_text_field(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Runs experimental Fresh-Chat Rollover for an idle Native Claude or Native Codex Coordinator v2.
pub(crate) async fn run_fresh_chat_rollover(
    state: &AppState,
    coordinator: &SessionKey,
    before_tokens: u64,
) -> RolloverOutcome {
    let prep_state = state.clone();
    let prep_key = coordinator.clone();
    let prepared = tokio::task::spawn_blocking(move || -> Result<_, String> {
        let db = crate::storage::open_gxserver_database(&prep_state.paths)
            .map_err(|e| format!("open db failed: {e}"))?;
        let repo = DomainRepository::new(&db, prep_state.metadata.server_id.as_str());
        let session = repo
            .get_session(&prep_key.0, &prep_key.1)
            .map_err(|e| format!("read session failed: {}", e.message))?
            .ok_or_else(|| "session not found".to_string())?;
        if !crate::acp::session_is_acp(&session) {
            return Err("session is not Native Chat".to_string());
        }
        let agent = crate::session_chat_follower::session_chat_agent_for_session(&session)
            .unwrap_or_default();
        if !matches!(agent.as_str(), "claude" | "codex") {
            return Err(format!(
                "agent \"{agent}\" does not support fresh-chat rollover"
            ));
        }
        let transcript_agent = resolve_session_chat_transcript_agent(Some(&agent))
            .ok_or_else(|| format!("unsupported transcript agent \"{agent}\""))?;
        let old_session_id =
            read_text_field(&session, "/runtimeSettings/agentSessionId").unwrap_or_default();
        let old_session_path = read_text_field(&session, "/runtimeSettings/agentSessionPath");
        let old_path = resolve_session_chat_transcript_path(
            transcript_agent,
            (!old_session_id.is_empty()).then_some(old_session_id.as_str()),
            old_session_path.as_deref(),
        );
        let old_end_offset = old_path
            .as_deref()
            .and_then(|p| fs::metadata(p).ok().map(|m| m.len()))
            .unwrap_or(0);
        let (wrapped_packet, user_messages_carried) =
            build_rollover_packet(&db, &prep_key, transcript_agent, old_path.as_deref());
        Ok((
            agent,
            transcript_agent,
            old_session_id,
            old_path,
            old_end_offset,
            wrapped_packet,
            user_messages_carried,
        ))
    })
    .await;

    let (
        agent,
        transcript_agent,
        old_session_id,
        old_path,
        old_end_offset,
        wrapped_packet,
        user_messages_carried,
    ) = match prepared {
        Ok(Ok(tuple)) => tuple,
        Ok(Err(reason)) => return RolloverOutcome::FallbackToCompact(reason),
        Err(err) => {
            return RolloverOutcome::FallbackToCompact(format!("prepare join error: {err}"))
        }
    };

    if crate::acp::channel::live(&coordinator.0, &coordinator.1, "send").is_none() {
        return RolloverOutcome::FallbackToCompact("Native Chat channel is not live".to_string());
    }
    let snapshot = match crate::acp::channel::request(
        &coordinator.0,
        &coordinator.1,
        "state",
        json!({}),
        Duration::from_secs(5),
    )
    .await
    {
        Ok(value) => value,
        Err(_) => {
            return RolloverOutcome::FallbackToCompact(
                "could not read Native Chat host state".to_string(),
            )
        }
    };
    if snapshot["working"] != json!(false)
        || snapshot["pendingPermissionCount"].as_u64().unwrap_or(0) > 0
        || !snapshot["pendingPermission"].is_null()
    {
        return RolloverOutcome::FallbackToCompact(
            "coordinator became busy before fresh-chat rollover".to_string(),
        );
    }

    let answer = match crate::acp::channel::request(
        &coordinator.0,
        &coordinator.1,
        "send",
        json!({ "text": "/clear", "images": [], "interrupt": false }),
        Duration::from_secs(60),
    )
    .await
    {
        Ok(value) => value,
        Err(err) => {
            return RolloverOutcome::FallbackToCompact(format!(
                "Native /clear failed before switching threads: {err:?}"
            ))
        }
    };

    let (new_session_id, new_path) = if answer["cleared"] == json!(true) {
        let next_id = read_text_field(&answer, "/sessionId").unwrap_or_default();
        if next_id.is_empty() || next_id == old_session_id {
            return RolloverOutcome::FallbackToCompact(
                "Native /clear did not produce a new conversation id".to_string(),
            );
        }
        let next_path_str = read_text_field(&answer, "/transcriptPath").unwrap_or_default();
        let child_pid = answer["childPid"].as_i64().unwrap_or_default();
        let adopt_state = state.clone();
        let adopt_coord = coordinator.clone();
        let prev_id = old_session_id.clone();
        let next_id_clone = next_id.clone();
        let next_path_clone = next_path_str.clone();
        let _ = tokio::task::spawn_blocking(move || {
            if let Ok(db) = crate::storage::open_gxserver_database(&adopt_state.paths) {
                let repo = DomainRepository::new(&db, &adopt_state.metadata.server_id);
                if crate::agents::apply_verified_rewind_session_identity(
                    &repo,
                    &adopt_coord.0,
                    &adopt_coord.1,
                    &prev_id,
                    &next_id_clone,
                    &next_path_clone,
                    child_pid,
                )
                .ok()
                    == Some(true)
                {
                    crate::zmx::invalidate_zmx_process_identity_cache();
                }
            }
        })
        .await;
        let resolved_new_path = resolve_session_chat_transcript_path(
            transcript_agent,
            Some(&next_id),
            (!next_path_str.is_empty()).then_some(next_path_str.as_str()),
        )
        .or_else(|| (!next_path_str.is_empty()).then(|| PathBuf::from(&next_path_str)));
        (next_id, resolved_new_path)
    } else {
        // Native Claude processes `/clear` asynchronously via stream-json `system/init`.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(CLAUDE_CLEAR_WAIT_MS);
        let mut found: Option<(String, Option<PathBuf>)> = None;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(CLAUDE_CLEAR_POLL_MS)).await;
            let ch = crate::acp::channel::channel_state(&coordinator.0, &coordinator.1);
            let working = ch
                .as_ref()
                .and_then(|v| v.get("working").and_then(Value::as_bool))
                .unwrap_or(false);
            let ch_sid = ch.as_ref().and_then(|v| read_text_field(v, "/sessionId"));
            let ch_path = ch
                .as_ref()
                .and_then(|v| read_text_field(v, "/transcriptPath"));
            if !working {
                if let Some(sid) = ch_sid.filter(|s| s != &old_session_id) {
                    let resolved = resolve_session_chat_transcript_path(
                        transcript_agent,
                        Some(&sid),
                        ch_path.as_deref(),
                    )
                    .or_else(|| ch_path.clone().map(PathBuf::from));
                    let path_for_db = resolved
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned())
                        .or(ch_path)
                        .unwrap_or_default();
                    let child_pid = ch
                        .as_ref()
                        .and_then(|v| v.get("childPid").and_then(Value::as_i64))
                        .unwrap_or_default();
                    let adopt_state = state.clone();
                    let adopt_coord = coordinator.clone();
                    let prev_id = old_session_id.clone();
                    let sid_clone = sid.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        if let Ok(db) = crate::storage::open_gxserver_database(&adopt_state.paths) {
                            let repo = DomainRepository::new(&db, &adopt_state.metadata.server_id);
                            let _ = crate::agents::apply_verified_rewind_session_identity(
                                &repo,
                                &adopt_coord.0,
                                &adopt_coord.1,
                                &prev_id,
                                &sid_clone,
                                &path_for_db,
                                child_pid,
                            );
                        }
                    })
                    .await;
                    found = Some((sid, resolved));
                    break;
                }
            }
        }
        match found {
            Some(pair) => pair,
            None => {
                return RolloverOutcome::FallbackToCompact(format!(
                    "Native {agent} /clear did not report a new conversation id within {}s",
                    CLAUDE_CLEAR_WAIT_MS / 1000
                ))
            }
        }
    };

    if let (Some(prev_path), Some(next_path)) = (old_path.as_ref(), new_path.as_ref()) {
        if canonical_key(prev_path) != canonical_key(next_path) {
            let hop = RolloverHop {
                prev_path: prev_path.to_string_lossy().into_owned(),
                prev_end_offset: old_end_offset,
                prev_session_id: old_session_id.clone(),
                created_at_ms: chrono::Utc::now().timestamp_millis(),
            };
            if let Err(err) = record_rollover_hop(&state.paths, next_path, hop) {
                let _ = state.logger.log_routine(
                    DiagnosticLogScenario::ServerLifecycle,
                    GxserverLogInput {
                        level: LogLevel::Warn,
                        event: "coordinatorFreshChatRolloverHopFailed".to_string(),
                        server_id: Some(state.metadata.server_id.clone()),
                        request_id: None,
                        client: None,
                        duration_ms: None,
                        error: Some(err),
                        details: Some(json!({
                            "coordinatorProjectId": coordinator.0,
                            "coordinatorSessionId": coordinator.1,
                            "newSessionId": new_session_id,
                        })),
                    },
                );
            }
        }
    }

    let packet_chars = wrapped_packet.chars().count();
    match crate::carry_on_compaction::send_like_coordinator(
        state,
        &coordinator.0,
        &coordinator.1,
        &wrapped_packet,
    )
    .await
    {
        Ok(()) => {
            let _ = state.logger.log_routine(
                DiagnosticLogScenario::ServerLifecycle,
                GxserverLogInput {
                    level: LogLevel::Info,
                    event: "coordinatorFreshChatRolloverCompleted".to_string(),
                    server_id: Some(state.metadata.server_id.clone()),
                    request_id: None,
                    client: None,
                    duration_ms: None,
                    error: None,
                    details: Some(json!({
                        "coordinatorProjectId": coordinator.0,
                        "coordinatorSessionId": coordinator.1,
                        "agent": agent,
                        "beforeTokens": before_tokens,
                        "oldSessionId": old_session_id,
                        "newSessionId": new_session_id,
                        "userMessagesCarried": user_messages_carried,
                        "packetChars": packet_chars,
                    })),
                },
            );
            RolloverOutcome::Completed
        }
        Err(err) => {
            if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
                let _ = super::drift::mark_compaction_needs_summary(&db, coordinator);
            }
            RolloverOutcome::ClearedSeedFailed(err)
        }
    }
}
