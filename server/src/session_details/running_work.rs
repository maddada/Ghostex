//! Whether a session's agent still has work running that its transcript shows, for Native idle
//! release. Native chats have no terminal footer, so the `backgroundWorkDetectedAt` marker (read
//! from a Terminal-based agent's footer) never covers them; the release sweep asks here instead.
//! BLOCKING.
//!
//! CDXC:SessionSleep 2026-11-27 DECISION: Coordinator follow-up: "a Native chat must never be released while Claude subagents started with run_in_background (or background Bash/Monitor) are still running, or while any agent reports background work we can read ... for OpenCode, Grok, Cursor, Pi and generic agents, add whatever signal each exposes, and where none exists, keep them alive while their last turn has open tool calls". So each agent answers with what its transcript records:
//! - Claude: background shells, monitors and `run_in_background` subagents without their `<task-notification>` (scan.rs).
//! - Codex: commands an `exec` answer left running (codex.rs).
//! - Pi and OMP: background jobs (`details.async.state: running`) without their `async-result` delivery.
//! - Every agent, these included: a tool call in the newest turn that has no result yet, unless that turn was interrupted. OpenCode, Grok, Cursor and the other agents record no background work Ghostex can read, so this is all they have.
//!
//! The 4-hour cap on all of these is the sweep's (`session_native_release::busy_pin_expired`).

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::lru_map::LruMap;
use crate::server::AppState;
use crate::session_chat::{
    read_transcript_file_version, resolve_session_chat_transcript_agent, SessionChatBlock,
    SessionChatMessage, SessionChatRole, SessionChatTranscriptAgent, SessionChatTurnLifecycleState,
    TranscriptFileVersion,
};
use crate::session_chat_tail::{read_session_chat_tail_page, SessionChatTailPage};

/// How many of the newest messages are read for the newest turn's tool calls.
const NEWEST_TURN_TAIL_LIMIT: usize = 120;
/// Cached `newest_turn_has_open_tool_call` boolean answers (~100 bytes each), preventing the
/// 60s native-release sweep from reading 120-message (~3 MB) tail pages across dozens of idle
/// sessions and evicting active chats out of `session_chat_tail_cache` (W130, Refs #2587).
const OPEN_TOOL_CALL_CACHE_CAPACITY: usize = 1024;

/// A turn the transcript shows running, background work the agent records as still running, or a
/// tool call of the newest turn still waiting for its result.
pub(crate) fn session_has_running_background_work(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    session: &Value,
) -> bool {
    // An unreadable Codex history cannot prove a writer is safe to release.
    let codex = session["agentId"] == "codex";
    let Ok(resolution) = crate::session_chat_read::resolve_session_chat_read_state(
        state, project_id, session_id, None,
    ) else {
        return codex;
    };
    // The transcript shows a turn still running, whatever the stored activity says.
    if resolution.working() {
        return true;
    }
    let (transcript_agent, transcript) = resolution.transcript();
    let Some(transcript) = transcript.map(Path::to_path_buf) else {
        return codex;
    };
    let agent = crate::session_chat_composer::session_chat_composer_agent_id(session);
    let background = match agent.as_deref() {
        Some("claude") => super::scan::scan_claude_transcript(&transcript).is_ok_and(|facts| {
            facts.has_timer_ahead(chrono::Utc::now().timestamp_millis())
                || facts.has_running_background_except(
                    &crate::session_chat_claude_background::ended_ids(&transcript),
                )
        }),
        Some("codex") => super::codex::scan_rollout(&transcript)
            .map_or(true, |facts| facts.has_running_background()),
        Some("pi" | "omp") => pi_running_job_count(&transcript).is_some_and(|count| count > 0),
        _ => false,
    };
    background
        || resolve_session_chat_transcript_agent(transcript_agent.or(agent.as_deref()))
            .is_some_and(|agent| newest_turn_has_open_tool_call(agent, &transcript))
}

#[derive(Clone, PartialEq, Eq)]
struct OpenToolCallCacheEntry {
    version: TranscriptFileVersion,
    rewinds: u64,
    omp_sidecar_len: u64,
    has_open: bool,
}

type OpenToolCallCacheKey = (std::mem::Discriminant<SessionChatTranscriptAgent>, PathBuf);

fn open_tool_call_cache() -> &'static Mutex<LruMap<OpenToolCallCacheKey, OpenToolCallCacheEntry>> {
    static CACHE: OnceLock<Mutex<LruMap<OpenToolCallCacheKey, OpenToolCallCacheEntry>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(LruMap::new(OPEN_TOOL_CALL_CACHE_CAPACITY)))
}

/// Whether the newest turn holds a tool call with no result yet. A turn the agent marked
/// interrupted is over, whatever it left unanswered.
fn newest_turn_has_open_tool_call(agent: SessionChatTranscriptAgent, transcript: &Path) -> bool {
    if agent == SessionChatTranscriptAgent::OpenCode {
        crate::session_chat_opencode::refresh_for_path(transcript);
    }
    let rewinds = crate::session_chat_rewind_state::session_chat_pending_rewind_generation();
    let omp_sidecar_len = if agent == SessionChatTranscriptAgent::Pi {
        crate::session_chat_omp_local::sidecar_len_for_transcript(transcript)
    } else {
        0
    };
    let key = (std::mem::discriminant(&agent), transcript.to_path_buf());
    let version = read_transcript_file_version(transcript).ok();
    if let Some(version) = version.as_ref() {
        if let Ok(mut cache) = open_tool_call_cache().lock() {
            if let Some(entry) = cache.get(&key) {
                if entry.version == *version
                    && entry.rewinds == rewinds
                    && entry.omp_sidecar_len == omp_sidecar_len
                {
                    return entry.has_open;
                }
            }
        }
    }
    let Ok(page) = read_session_chat_tail_page(agent, transcript, NEWEST_TURN_TAIL_LIMIT, None)
    else {
        return agent == SessionChatTranscriptAgent::Codex;
    };
    let SessionChatTailPage::Page {
        messages,
        lifecycle,
        ..
    } = &*page
    else {
        return agent == SessionChatTranscriptAgent::Codex;
    };
    let has_open = !lifecycle
        .as_ref()
        .is_some_and(|lifecycle| lifecycle.state == SessionChatTurnLifecycleState::Interrupted)
        && has_open_tool_call(newest_turn(messages));
    if let Some(version) = version {
        let current_sidecar_len = if agent == SessionChatTranscriptAgent::Pi {
            crate::session_chat_omp_local::sidecar_len_for_transcript(transcript)
        } else {
            0
        };
        if read_transcript_file_version(transcript).ok().as_ref() == Some(&version)
            && crate::session_chat_rewind_state::session_chat_pending_rewind_generation() == rewinds
            && current_sidecar_len == omp_sidecar_len
        {
            if let Ok(mut cache) = open_tool_call_cache().lock() {
                cache.insert(
                    key,
                    OpenToolCallCacheEntry {
                        version,
                        rewinds,
                        omp_sidecar_len,
                        has_open,
                    },
                );
            }
        }
    }
    has_open
}

/// The messages from the newest prompt on: the last user message with text and no tool result
/// (Claude records tool results as user messages).
fn newest_turn(messages: &[SessionChatMessage]) -> &[SessionChatMessage] {
    let prompt = messages.iter().rposition(|message| {
        message.role == SessionChatRole::User
            && message
                .blocks
                .iter()
                .any(|block| matches!(block, SessionChatBlock::Text { .. }))
            && !message
                .blocks
                .iter()
                .any(|block| matches!(block, SessionChatBlock::ToolResult { .. }))
    });
    prompt.map_or(messages, |at| &messages[at..])
}

/// Calls are matched to results by the agent's call id; calls an agent records without ids are
/// matched by count.
fn has_open_tool_call(messages: &[SessionChatMessage]) -> bool {
    let mut open: HashSet<&str> = HashSet::new();
    let mut answered: HashSet<&str> = HashSet::new();
    let (mut calls_without_id, mut results_without_id) = (0usize, 0usize);
    for block in messages.iter().flat_map(|message| &message.blocks) {
        match block {
            SessionChatBlock::ToolCall { call_id, .. } => match call_id.as_deref() {
                Some(id) => {
                    open.insert(id);
                }
                None => calls_without_id += 1,
            },
            SessionChatBlock::ToolResult { call_id, .. } => match call_id.as_deref() {
                Some(id) => {
                    answered.insert(id);
                }
                None => results_without_id += 1,
            },
            _ => {}
        }
    }
    open.iter().any(|id| !answered.contains(id)) || calls_without_id > results_without_id
}

/// How many Pi or OMP background jobs are running: a tool result whose
/// `details.async.state` is `running` names the job, and the `async-result` message that delivers
/// it ends it. A process start does not end them, so a crashed agent's jobs are released by the
/// sweep's 4-hour cap.
pub(super) fn pi_running_job_count(transcript: &Path) -> Option<usize> {
    let file = std::fs::File::open(transcript).ok()?;
    let mut running: HashSet<String> = HashSet::new();
    for line in BufReader::new(file).split(b'\n').map_while(Result::ok) {
        let text = String::from_utf8_lossy(&line);
        if !text.contains("\"jobId\"") {
            continue;
        }
        let Ok(record) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if let Some(job) = record
            .pointer("/message/details/async")
            .filter(|job| job.get("state").and_then(Value::as_str) == Some("running"))
            .and_then(|job| job.get("jobId"))
            .and_then(Value::as_str)
        {
            running.insert(job.to_string());
        }
        // OMP's job delivery (`OMP_ASYNC_RESULT` in gx-chat-core transcript/background_rows.rs).
        if record.get("customType").and_then(Value::as_str) == Some("async-result") {
            for job in record
                .pointer("/details/jobs")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let Some(id) = job.get("jobId").and_then(Value::as_str) {
                    running.remove(id);
                }
            }
        }
    }
    Some(running.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn bump_mtime(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn newest_turn_open_tool_call_cache_tracks_append_result_interrupt_rewrite_swap_and_rewind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("open-tool.jsonl");
        let u1 = json!({
            "type": "user",
            "uuid": "u1",
            "parentUuid": null,
            "timestamp": "2026-12-28T10:00:00.000Z",
            "message": {"role": "user", "content": "run check"}
        });
        let a_call = json!({
            "type": "assistant",
            "uuid": "a1",
            "parentUuid": "u1",
            "timestamp": "2026-12-28T10:00:01.000Z",
            "message": {"role": "assistant", "content": [{"type": "tool_use", "id": "call_1", "name": "Bash", "input": {"command": "echo hi"}}]}
        });
        std::fs::write(&path, format!("{u1}\n{a_call}\n")).unwrap();
        bump_mtime(&path, 1_798_410_000);

        // Open tool call -> true (and steady-state repeat hits cache cleanly).
        assert!(newest_turn_has_open_tool_call(
            SessionChatTranscriptAgent::Claude,
            &path
        ));
        assert!(newest_turn_has_open_tool_call(
            SessionChatTranscriptAgent::Claude,
            &path
        ));

        // Append matching tool result -> false.
        let r_call = json!({
            "type": "user",
            "uuid": "r1",
            "parentUuid": "a1",
            "timestamp": "2026-12-28T10:00:02.000Z",
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": "call_1", "content": "hi"}]}
        });
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            writeln!(f, "{r_call}").unwrap();
        }
        bump_mtime(&path, 1_798_410_010);
        assert!(!newest_turn_has_open_tool_call(
            SessionChatTranscriptAgent::Claude,
            &path
        ));

        // Atomic swap back to an open tool call -> true.
        let tmp = dir.path().join("open-tool-swap.tmp");
        std::fs::write(&tmp, format!("{u1}\n{a_call}\n")).unwrap();
        bump_mtime(&tmp, 1_798_410_010);
        std::fs::rename(&tmp, &path).unwrap();
        assert!(newest_turn_has_open_tool_call(
            SessionChatTranscriptAgent::Claude,
            &path
        ));

        // Shrink/rewind to just the user prompt -> false.
        std::fs::write(&path, format!("{u1}\n")).unwrap();
        bump_mtime(&path, 1_798_410_020);
        assert!(!newest_turn_has_open_tool_call(
            SessionChatTranscriptAgent::Claude,
            &path
        ));
    }
}
