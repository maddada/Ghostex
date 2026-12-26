//! How large a Claude chat was when it last answered, from its own transcript.
//!
//! CDXC:SessionChat 2026-12-23 DECISION: The user picked "Ghostex remembers each Claude chat's last known size, so the card can show on the first message after a restart" (14.1.0 warnings page, compact: A). Claude reports no size until its first answer after it starts, so the "compact first?" card had nothing to go by on the one message it matters most for.
//!
//! CDXC:SessionChat 2026-12-23 WHY: Nothing is stored for it: Claude writes each reply's token counts into the transcript, which also stays right when the chat went on outside Ghostex. A chat whose newest size is from before a compaction has no known size.
//! SEE-ALSO: packages/gx-chat-core/src/composer/compact_prompt.rs, which reads the size as `contextUsage`.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::SystemTime;

use serde_json::Value;

/// The ends of the transcript tried in turn: the newest reply is nearly always in the first, and
/// a turn that ended in large tool results needs a larger one.
const TAILS: [u64; 3] = [32 * 1024, 256 * 1024, 4 * 1024 * 1024];
const REMEMBERED: usize = 512;

type Stamp = (u64, Option<SystemTime>);

fn answers() -> &'static Mutex<HashMap<PathBuf, (Stamp, Option<u64>)>> {
    static ANSWERS: OnceLock<Mutex<HashMap<PathBuf, (Stamp, Option<u64>)>>> = OnceLock::new();
    ANSWERS.get_or_init(Mutex::default)
}

/// BLOCKING (a `stat`, and a tail read only when the transcript changed since the last look).
/// The tokens in the chat's context at its newest reply; `None` when it has none, or compacted or
/// rewound since (a rewound chat keeps the replies it dropped in the file until its next prompt).
pub(crate) fn last_size(transcript: &Path) -> Option<u64> {
    if crate::session_chat_rewind_state::session_chat_pending_rewind(transcript).is_some() {
        return None;
    }
    let metadata = std::fs::metadata(transcript).ok()?;
    let stamp = (metadata.len(), metadata.modified().ok());
    let known = answers()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(transcript)
        .copied();
    if let Some((_, size)) = known.filter(|(at, _)| *at == stamp) {
        return size;
    }
    let size = read_size(transcript, stamp.0);
    let mut answers = answers().lock().unwrap_or_else(PoisonError::into_inner);
    if answers.len() > REMEMBERED {
        answers.clear();
    }
    answers.insert(transcript.to_path_buf(), (stamp, size));
    size
}

/// The window a chat of `size` tokens runs in when Claude has not said: 1M when its model asks for
/// it or the chat is already past 200K, otherwise unknown.
pub(crate) fn window_for(size: u64, model: Option<&str>) -> Option<u64> {
    let asked = model.is_some_and(|model| model.trim().to_ascii_lowercase().ends_with("[1m]"));
    (asked || size > 200_000).then_some(1_000_000)
}

fn read_size(transcript: &Path, length: u64) -> Option<u64> {
    for tail in TAILS {
        let text = read_tail(transcript, length, tail)?;
        if let Some(size) = text.lines().rev().find_map(size_at) {
            return size;
        }
        if tail >= length {
            break;
        }
    }
    None
}

fn read_tail(transcript: &Path, length: u64, tail: u64) -> Option<String> {
    let mut file = std::fs::File::open(transcript).ok()?;
    file.seek(SeekFrom::Start(length.saturating_sub(tail)))
        .ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// What one row says: `Some(Some(size))` for a reply of the main chat, `Some(None)` for a
/// compaction, `None` for every other row.
fn size_at(line: &str) -> Option<Option<u64>> {
    if !line.contains("\"usage\"") && !line.contains("\"compact_boundary\"") {
        return None;
    }
    let row: Value = serde_json::from_str(line).ok()?;
    if row["isSidechain"] == true || super::claude_in_place_compaction::is_compaction_row(&row) {
        return None;
    }
    if row["type"] == "system" && row["subtype"] == "compact_boundary" {
        return Some(None);
    }
    let message = &row["message"];
    if row["type"] != "assistant" || message["model"] == "<synthetic>" {
        return None;
    }
    let count = |key: &str| message["usage"][key].as_u64().unwrap_or(0);
    let size = count("input_tokens")
        + count("cache_read_input_tokens")
        + count("cache_creation_input_tokens");
    (size > 0).then_some(Some(size))
}
