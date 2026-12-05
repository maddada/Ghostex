//! A read-only copy of a T3 Code thread whose agent transcript is gone: T3 Code's own messages,
//! written as an ordinary Claude Code or Codex transcript so Native chat reads it with the reader
//! it already has, and its pictures copied next to it so they show even after T3 Code cleans up.
//!
//! CDXC:ChatImport 2026-12-03 WHY:
//! Writing the agent's own transcript shape (Claude: `user`/`assistant` records; Codex:
//! `item_completed` UserMessage/AgentMessage events) keeps one transcript reader per agent instead
//! of a second, T3-only one. A picture is written as an image block with its file `path`, which
//! both readers already show (`image_ref_block`, Codex `local_image`).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{t3_code, Candidate};

/// Writes the read-only copy of `candidate` under `data_dir` and answers its path. Writing it
/// again (a refresh) replaces it.
pub(crate) fn write_read_only_transcript(
    data_dir: &Path,
    candidate: &Candidate,
) -> Result<PathBuf, String> {
    let t3 = candidate
        .t3
        .as_ref()
        .ok_or_else(|| "Only T3 Code chats need a read-only copy.".to_string())?;
    let safe = |text: &str| {
        text.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect::<String>()
    };
    let folder = data_dir.join("imported-chats").join("t3-code");
    let files = folder.join("files").join(safe(&t3.thread_id));
    fs::create_dir_all(&files).map_err(|error| error.to_string())?;
    let messages = t3_code::read_messages(&t3.database, &t3.thread_id)?;
    let session_id = candidate
        .agent_session_id
        .clone()
        .unwrap_or_else(|| t3.thread_id.clone());
    let mut lines = Vec::new();
    if candidate.agent == "codex" {
        lines.push(json!({
            "timestamp": messages.first().and_then(|m| m.created.clone()),
            "type": "session_meta",
            "payload": { "id": session_id, "cwd": candidate.cwd, "originator": "T3 Code" },
        }));
    }
    for (index, message) in messages.iter().enumerate() {
        let role = match message.role.as_str() {
            "user" => "user",
            "assistant" => "assistant",
            _ => continue,
        };
        let mut blocks = Vec::new();
        if !message.text.trim().is_empty() {
            blocks.push(json!({ "type": "text", "text": message.text }));
        }
        for attachment in &message.attachments {
            let Some(source) = t3_code::attachment_file(&t3.attachments, attachment) else {
                blocks.push(
                    json!({ "type": "text", "text": format!("Attachment: {}", attachment.name) }),
                );
                continue;
            };
            let name = source
                .file_name()
                .map(|name| name.to_os_string())
                .unwrap_or_default();
            let copy = files.join(name);
            if !copy.is_file() {
                fs::copy(&source, &copy).map_err(|error| error.to_string())?;
            }
            let path = copy.to_string_lossy().into_owned();
            if attachment.kind == "image" {
                blocks.push(if candidate.agent == "codex" {
                    json!({ "type": "local_image", "path": path })
                } else {
                    json!({ "type": "image", "path": path, "alt": attachment.name })
                });
            } else {
                blocks.push(json!({ "type": "text", "text": format!("Attachment: {} ({path})", attachment.name) }));
            }
        }
        if blocks.is_empty() {
            continue;
        }
        let id = format!("{}-{index}", safe(&t3.thread_id));
        lines.push(if candidate.agent == "codex" {
            let content: Vec<Value> = blocks
                .into_iter()
                .map(|mut block| {
                    if role == "assistant" && block["type"] == "text" {
                        block["type"] = json!("Text");
                    }
                    block
                })
                .collect();
            json!({
                "timestamp": message.created,
                "type": "event_msg",
                "payload": {
                    "type": "item_completed",
                    "item": {
                        "type": if role == "user" { "UserMessage" } else { "AgentMessage" },
                        "id": id,
                        "content": content,
                    },
                },
            })
        } else {
            json!({
                "type": role,
                "uuid": id,
                "sessionId": session_id,
                "timestamp": message.created,
                "cwd": candidate.cwd,
                "message": { "role": role, "content": blocks },
            })
        });
    }
    let path = folder.join(format!("{}.jsonl", safe(&t3.thread_id)));
    let partial = folder.join(format!(".{}.partial", safe(&t3.thread_id)));
    let mut file = fs::File::create(&partial).map_err(|error| error.to_string())?;
    for line in lines {
        writeln!(file, "{line}").map_err(|error| error.to_string())?;
    }
    file.sync_all().map_err(|error| error.to_string())?;
    fs::rename(&partial, &path).map_err(|error| error.to_string())?;
    Ok(path)
}
