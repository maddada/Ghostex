//! The chat transcript of a Native Muse Code session: one Ghostex chat row per finished MSP item,
//! appended to `<gxserver state>/muse-chat-mirror/<sessionId>.jsonl` (read back by
//! `crate::session_chat_muse`), plus a `museLifecycle` line when a turn starts and ends.
//!
//! CDXC:AgentProviders 2026-11-29 WHY: Muse Code's own `session.jsonl` is its internal event log
//! (MSP serves the folded view instead), so the driver writes the rows the chat reads, the way the
//! OpenCode driver does. MSP's `item/completed` carries each item's final form, so the file only
//! grows and the follower tails it like any agent's transcript.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::session_chat::{
    text_block, SessionChatBlock, SessionChatCompaction, SessionChatMessage, SessionChatRole,
    SessionChatSource,
};

/// The folder of every Muse Code chat's rows (Search by Prompt reads it too).
pub(crate) fn mirror_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("muse-chat-mirror")
}

/// Where the chat rows of Muse Code session `session_id` live.
pub(crate) fn mirror_path(session_id: &str) -> PathBuf {
    mirror_dir().join(format!("{session_id}.jsonl"))
}

/// MSP session ids are UUIDs; anything else never names a file or a `muse resume` word. It starts
/// with a hex digit, so it never reads as a flag.
/// SEE-ALSO: `is_muse_session_id` in packages/find/src/scan/muse.rs (the same rule for Search by Prompt).
pub(crate) fn is_safe_session_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_hexdigit)
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn append_line(path: &Path, line: &Value) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) else {
        return;
    };
    let mut bytes = serde_json::to_vec(line).unwrap_or_default();
    bytes.push(b'\n');
    let _ = file.write_all(&bytes);
}

fn append_row(path: &Path, row: &SessionChatMessage) {
    if let Ok(value) = serde_json::to_value(row) {
        append_line(path, &value);
    }
}

/// A fork's chat starts as a copy of its source's rows, because MSP `session/fork` copies every
/// completed turn. A turn the source was still running is left out, as Muse Code leaves it out,
/// and so is the source's `museSession` line: the fork writes its own folder and model.
pub(super) fn copy_for_fork(source_id: &str, fork_id: &str) {
    let target = mirror_path(fork_id);
    if target.exists() {
        return;
    }
    let Ok(text) = fs::read_to_string(mirror_path(source_id)) else {
        return;
    };
    let mut lines: Vec<&str> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .filter(|l| {
            serde_json::from_str::<Value>(l).map_or(true, |v| v.get("museSession").is_none())
        })
        .collect();
    let last_lifecycle = lines.iter().rposition(|line| {
        serde_json::from_str::<Value>(line)
            .ok()
            .is_some_and(|v| v.get("museLifecycle").is_some())
    });
    if let Some(at) = last_lifecycle {
        let lifecycle = serde_json::from_str::<Value>(lines[at]).unwrap_or(Value::Null);
        if lifecycle
            .pointer("/museLifecycle/state")
            .and_then(Value::as_str)
            == Some("working")
        {
            let user_row = lifecycle
                .pointer("/museLifecycle/turnId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            lines.truncate(at);
            lines.retain(|line| {
                serde_json::from_str::<Value>(line)
                    .ok()
                    .and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_string))
                    .is_none_or(|id| id != user_row)
            });
        }
    }
    if let Some(parent) = target.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let mut out = lines.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    let _ = fs::write(target, out);
}

/// Records the folder and model a chat runs on, once, so Search by Prompt can show where a
/// prompt was typed (`scan_muse` in packages/find reads the `museSession` line; the chat
/// reader skips it). A chat started before this line existed gets it on its next open.
pub(super) fn note_session(path: &Path, cwd: &str, model: Option<&str>) {
    if fs::read_to_string(path).is_ok_and(|text| text.contains("\"museSession\"")) {
        return;
    }
    append_line(
        path,
        &json!({ "museSession": { "cwd": cwd, "model": model.unwrap_or_default() } }),
    );
}

/// A turn started or ended; `user_row` is the id of the turn's first user row.
pub(super) fn append_lifecycle(path: &Path, state: &str, user_row: &str, timestamp: i64) {
    append_line(
        path,
        &json!({
            "museLifecycle": { "state": state, "turnId": user_row, "timestamp": timestamp }
        }),
    );
}

fn row(
    id: String,
    role: SessionChatRole,
    blocks: Vec<SessionChatBlock>,
    timestamp: i64,
    turn_id: Option<String>,
) -> SessionChatMessage {
    SessionChatMessage {
        id,
        role,
        blocks,
        timestamp: Some(timestamp),
        source: SessionChatSource::Transcript,
        turn_id,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    }
}

fn str_field<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// RFC 3339 `recordedAt`, else `fallback_ms`.
fn item_time(item: &Value, fallback_ms: i64) -> i64 {
    str_field(item, "recordedAt")
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.timestamp_millis())
        .unwrap_or(fallback_ms)
}

/// The chat rows one finished MSP item becomes (none for kinds the chat does not draw).
pub(super) fn rows_for_item(item: &Value, fallback_ms: i64) -> Vec<SessionChatMessage> {
    let Some(item_id) = str_field(item, "itemId") else {
        return Vec::new();
    };
    let ts = item_time(item, fallback_ms);
    let turn = str_field(item, "turnId").map(str::to_string);
    let status = str_field(item, "status").unwrap_or("completed");
    match str_field(item, "kind").unwrap_or("") {
        "userMessage" => {
            if item.get("retracted").and_then(Value::as_bool) == Some(true) {
                return Vec::new();
            }
            let text = str_field(item, "displayText")
                .or_else(|| str_field(item, "text"))
                .unwrap_or_default();
            if text.is_empty() {
                return Vec::new();
            }
            vec![row(
                item_id.to_string(),
                SessionChatRole::User,
                vec![text_block(text)],
                ts,
                turn,
            )]
        }
        "agentMessage" => {
            let Some(text) = str_field(item, "text") else {
                return Vec::new();
            };
            vec![row(
                item_id.to_string(),
                SessionChatRole::Assistant,
                vec![text_block(text)],
                ts,
                turn,
            )]
        }
        "reasoning" => {
            let summary = item
                .get("summary")
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n")
                })
                .filter(|s| !s.is_empty())
                .or_else(|| str_field(item, "text").map(str::to_string));
            let Some(text) = summary else {
                return Vec::new();
            };
            vec![row(
                item_id.to_string(),
                SessionChatRole::Reasoning,
                vec![text_block(text)],
                ts,
                turn,
            )]
        }
        "toolCall" => {
            let name = str_field(item, "tool").unwrap_or("tool").to_string();
            let input = str_field(item, "args")
                .map(|raw| {
                    serde_json::from_str::<Value>(raw).unwrap_or_else(|_| json!({ "args": raw }))
                })
                .unwrap_or(Value::Null);
            let call = row(
                format!("{item_id}:call"),
                SessionChatRole::Assistant,
                vec![SessionChatBlock::ToolCall {
                    name,
                    input,
                    call_id: Some(item_id.to_string()),
                }],
                ts,
                turn.clone(),
            );
            let failed = matches!(status, "failed" | "rejected" | "cancelled" | "timedOut");
            let output = str_field(item, "visibleOutput")
                .or_else(|| str_field(item, "failureReason"))
                .or_else(|| str_field(item, "statusLine"))
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if failed {
                        format!("Tool call {status}.")
                    } else {
                        String::new()
                    }
                });
            let result = row(
                format!("{item_id}:result"),
                SessionChatRole::Tool,
                vec![SessionChatBlock::ToolResult {
                    output,
                    is_error: failed.then_some(true),
                    call_id: Some(item_id.to_string()),
                    patch: None,
                }],
                ts,
                turn,
            );
            vec![call, result]
        }
        "userShell" => {
            let command = str_field(item, "commandText").unwrap_or_default();
            let output = str_field(item, "visibleOutput").unwrap_or_default();
            let text = match (command.is_empty(), output.is_empty()) {
                (true, true) => return Vec::new(),
                (false, true) => format!("$ {command}"),
                (true, false) => output.to_string(),
                (false, false) => format!("$ {command}\n{output}"),
            };
            vec![row(
                item_id.to_string(),
                SessionChatRole::Tool,
                vec![SessionChatBlock::ToolResult {
                    output: text,
                    is_error: None,
                    call_id: None,
                    patch: None,
                }],
                ts,
                turn,
            )]
        }
        "subagent" => {
            let objective = str_field(item, "objective").unwrap_or_default();
            let role_name = str_field(item, "role").unwrap_or("subagent");
            let result_text = item
                .get("result")
                .and_then(|r| {
                    r.get("summary")
                        .or_else(|| r.get("text"))
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| str_field(item, "failureReason"))
                .unwrap_or_default();
            let call = row(
                format!("{item_id}:call"),
                SessionChatRole::Assistant,
                vec![SessionChatBlock::ToolCall {
                    name: "Task".to_string(),
                    input: json!({ "description": role_name, "prompt": objective }),
                    call_id: Some(item_id.to_string()),
                }],
                ts,
                turn.clone(),
            );
            let result = row(
                format!("{item_id}:result"),
                SessionChatRole::Tool,
                vec![SessionChatBlock::ToolResult {
                    output: result_text.to_string(),
                    is_error: (status != "completed").then_some(true),
                    call_id: Some(item_id.to_string()),
                    patch: None,
                }],
                ts,
                turn,
            );
            vec![call, result]
        }
        "compaction" => {
            if str_field(item, "outcome") != Some("compacted") {
                return Vec::new();
            }
            let mut message = row(
                item_id.to_string(),
                SessionChatRole::System,
                vec![text_block("Conversation compacted.")],
                ts,
                turn,
            );
            message.compaction = SessionChatCompaction::from_counts(
                item.get("tokensBefore").and_then(Value::as_u64),
                item.get("tokensAfter").and_then(Value::as_u64),
            );
            vec![message]
        }
        "systemNotice" => {
            let Some(text) = str_field(item, "text").or_else(|| str_field(item, "fallbackText"))
            else {
                return Vec::new();
            };
            vec![row(
                item_id.to_string(),
                SessionChatRole::System,
                vec![text_block(text)],
                ts,
                turn,
            )]
        }
        _ => Vec::new(),
    }
}

/// Append the rows of one finished item.
pub(super) fn append_item(path: &Path, item: &Value, fallback_ms: i64) -> Vec<String> {
    let rows = rows_for_item(item, fallback_ms);
    let ids = rows.iter().map(|r| r.id.clone()).collect();
    for r in &rows {
        append_row(path, r);
    }
    ids
}
