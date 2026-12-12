//! Read existing Native Cursor transcripts, including their child chats.
//! Keep these paths independent of launch support so upgrades retain history.
use std::fs;
use std::path::PathBuf;

use serde_json::Value;

pub(crate) fn cursor_native_transcript_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("cursor-native-transcripts")
}

/// Live transcript path for a Native Cursor session, if `session_id` is safe.
pub(crate) fn cursor_native_transcript_path(session_id: &str) -> Option<PathBuf> {
    if !crate::session_chat_cursor_mirror::is_safe_cursor_session_id(session_id) {
        return None;
    }
    Some(cursor_native_transcript_dir().join(format!("{session_id}.jsonl")))
}

/// Sidecar metadata path recording the raw Terminal jsonl byte length that seeded this Native
/// transcript, so switching back to Terminal mode can append only new Terminal lines cleanly.
pub(crate) fn cursor_native_transcript_meta_path(session_id: &str) -> Option<PathBuf> {
    if !crate::session_chat_cursor_mirror::is_safe_cursor_session_id(session_id) {
        return None;
    }
    Some(cursor_native_transcript_dir().join(format!("{session_id}.meta.json")))
}

const CHILD_ID_MAX_LENGTH: usize = 160;

/// A child id Cursor minted (`<agentId>` or `<agentId>.<run>`) that is safe as a file name.
pub(crate) fn is_safe_cursor_child_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= CHILD_ID_MAX_LENGTH
        && !id.starts_with('.')
        && !id.contains("..")
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn subagent_dir() -> PathBuf {
    cursor_native_transcript_dir().join("subagents")
}

/// The transcript a Native Cursor child writes, if `id` is safe.
pub(crate) fn cursor_subagent_transcript_path(id: &str) -> Option<PathBuf> {
    is_safe_cursor_child_id(id).then(|| subagent_dir().join(format!("{id}.jsonl")))
}

fn meta_path(id: &str) -> Option<PathBuf> {
    is_safe_cursor_child_id(id).then(|| subagent_dir().join(format!("{id}.meta.json")))
}

/// One Native Cursor child the viewer can open.
pub(crate) struct CursorSubagentRecord {
    pub(crate) id: String,
    pub(crate) path: PathBuf,
    pub(crate) name: String,
    pub(crate) agent_type: Option<String>,
    pub(crate) model: Option<String>,
}

fn read_record(id: &str, meta: &Value) -> Option<CursorSubagentRecord> {
    let path = cursor_subagent_transcript_path(id)?;
    let text = |key: &str| {
        meta.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    Some(CursorSubagentRecord {
        id: id.to_string(),
        path,
        name: text("task")
            .or_else(|| text("name"))
            .unwrap_or_else(|| id.to_string()),
        agent_type: text("name"),
        model: text("model"),
    })
}

/// The child of `root_id` that `selector` names: its id, or else (a Task row read before Cursor
/// announced the child) the only child whose task or type is that text. A child of another lead is
/// never returned.
pub(crate) fn resolve_cursor_subagent(
    root_id: &str,
    selector: &str,
) -> anyhow::Result<CursorSubagentRecord> {
    let read_meta = |id: &str| -> Option<Value> {
        let raw = fs::read(meta_path(id)?).ok()?;
        serde_json::from_slice::<Value>(&raw)
            .ok()
            .filter(|meta| meta.get("rootId").and_then(Value::as_str) == Some(root_id))
    };
    if let Some(meta) = is_safe_cursor_child_id(selector)
        .then(|| read_meta(selector))
        .flatten()
    {
        return read_record(selector, &meta)
            .ok_or_else(|| anyhow::anyhow!("This subagent's transcript is not available yet."));
    }
    let mut matches = Vec::new();
    for entry in fs::read_dir(subagent_dir()).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".meta.json"))
        else {
            continue;
        };
        let Some(meta) = read_meta(id) else {
            continue;
        };
        let matches_text = ["task", "name"]
            .iter()
            .any(|key| meta.get(*key).and_then(Value::as_str).map(str::trim) == Some(selector));
        if matches_text {
            matches.extend(read_record(id, &meta));
        }
    }
    anyhow::ensure!(
        matches.len() <= 1,
        "Several subagents share this name. Open the agent from the Subagents menu."
    );
    matches
        .pop()
        .ok_or_else(|| anyhow::anyhow!("This subagent's transcript is not available yet."))
}
