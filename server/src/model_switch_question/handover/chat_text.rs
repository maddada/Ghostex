//! The part of a Claude conversation its summary is written from: only what leads to the row it
//! goes back to, so what a safety check stopped is never read out, nor any part the user took back
//! before.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader};
use std::path::Path;

use serde_json::{json, Value};

use crate::ghostex_cli::session_chat_transcript::{effective_role, message_text};

/// All the text a summary is written from (about 50,000 tokens).
const TOTAL_CHARS: usize = 200_000;
/// How much of it is the newest work in full: every answer, and a line per tool call. Before that
/// only the user's messages and Claude's closing answers are kept.
const DETAIL_CHARS: usize = 60_000;
/// The longest a single message may be; its middle is left out.
const MESSAGE_CHARS: usize = 4_000;
const TOOL_CHARS: usize = 160;

struct Row {
    parent: Option<String>,
    said: Option<Said>,
}

/// What one row says.
struct Said {
    user: bool,
    /// The text alone.
    words: String,
    /// The text and a line per tool call.
    full: String,
}

/// The conversation that ends at `leaf_id`, oldest first; empty when nothing was said. BLOCKING.
pub(super) fn before(path: &Path, leaf_id: &str) -> std::io::Result<String> {
    let mut rows = HashMap::new();
    let mut lines = BufReader::new(std::fs::File::open(path)?);
    let mut line = Vec::new();
    while {
        line.clear();
        lines.read_until(b'\n', &mut line)? > 0
    } {
        if let Some((id, row)) = read_row(&String::from_utf8_lossy(&line)) {
            rows.insert(id, row);
        }
    }
    let mut said = Vec::new();
    let mut cursor = Some(leaf_id.to_string());
    // Removing each row as it is read ends a chain that would loop.
    while let Some(row) = cursor.and_then(|id| rows.remove(&id)) {
        said.extend(row.said);
        cursor = row.parent;
    }
    Ok(fit(&said))
}

fn read_row(line: &str) -> Option<(String, Row)> {
    let record: Value = serde_json::from_str(line).ok()?;
    let is = |key: &str| record.get(key) == Some(&Value::Bool(true));
    let field = |key: &str| record.get(key).and_then(Value::as_str);
    if is("isSidechain") {
        return None;
    }
    let id = field("uuid")?.to_string();
    let parent = field("parentUuid")
        // Before a compaction: the chat itself says more than Claude's own summary of it.
        .or_else(|| field("logicalParentUuid"))
        .map(str::to_string);
    let speaks = matches!(field("type"), Some("user" | "assistant"))
        && !is("isMeta")
        && !is("isApiErrorMessage")
        && !is("isCompactSummary");
    let said = speaks.then(|| said(line)).flatten();
    Some((id, Row { parent, said }))
}

fn said(line: &str) -> Option<Said> {
    let message = crate::session_chat_decode_claude::decode_claude_transcript_line(line, "")?;
    let mut message = serde_json::to_value(message).ok()?;
    let user = match effective_role(&message) {
        "user" => true,
        "assistant" => false,
        _ => return None,
    };
    let full = message_text(&message, TOOL_CHARS);
    if let Some(blocks) = message.get_mut("blocks").and_then(Value::as_array_mut) {
        blocks.retain(|block| block.get("type") == Some(&json!("text")));
    }
    let words = message_text(&message, TOOL_CHARS);
    // Without what Ghostex added under the user's words for Claude.
    let own = |text: &str| match user {
        true => ghostex_gx_chat_core::session::appended_notes::without_added_notes(text),
        false => text.to_string(),
    };
    (!full.trim().is_empty()).then(|| Said {
        user,
        words: shorten(own(&words).trim()),
        full: shorten(own(&full).trim()),
    })
}

fn shorten(text: &str) -> String {
    let count = text.chars().count();
    if count <= MESSAGE_CHARS {
        return text.to_string();
    }
    let start: String = text.chars().take(MESSAGE_CHARS * 2 / 3).collect();
    let end: String = text.chars().skip(count - MESSAGE_CHARS / 3).collect();
    format!("{start}\n[…]\n{end}")
}

/// `said`, newest first, as text that fits, oldest first. The chat's first message always stays.
fn fit(said: &[Said]) -> String {
    let first = said.iter().rposition(|entry| entry.user);
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0;
    let mut skipped = false;
    // The next answer with words, going back, ends a turn.
    let mut closing = true;
    for (index, entry) in said.iter().enumerate() {
        let ends_turn = closing && !entry.user && !entry.words.is_empty();
        if entry.user {
            closing = true;
        } else if ends_turn {
            closing = false;
        }
        let text = if used < DETAIL_CHARS {
            &entry.full
        } else if entry.user || ends_turn {
            &entry.words
        } else {
            continue;
        };
        if text.is_empty() {
            continue;
        }
        let who = if entry.user { "User" } else { "Claude" };
        let block = format!("[{who}]\n{text}");
        let size = block.chars().count() + 2;
        if used + size > TOTAL_CHARS && Some(index) != first {
            skipped = true;
            continue;
        }
        if skipped && Some(index) == first {
            kept.push("[Older messages are not shown here.]".to_string());
        }
        used += size;
        kept.push(block);
    }
    kept.reverse();
    kept.join("\n\n")
}
