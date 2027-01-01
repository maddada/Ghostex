//! How large a Claude chat was when it last answered, from its own transcript.
//!
//! CDXC:SessionChat 2026-12-23 DECISION: The user picked "Ghostex remembers each Claude chat's last known size, so the card can show on the first message after a restart" (14.1.0 warnings page, compact: A). Claude reports no size until its first answer after it starts, so the "compact first?" card had nothing to go by on the one message it matters most for.
//!
//! CDXC:SessionChat 2026-12-23 WHY: Nothing is stored for it: Claude writes each reply's token counts into the transcript, which also stays right when the chat went on outside Ghostex. A chat whose newest size is from before a compaction has no known size.
//! SEE-ALSO: packages/gx-chat-core/src/composer/compact_prompt.rs, which reads the size as `contextUsage`.

use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
};

use serde_json::Value;

use crate::session_chat_history_facts::{history_facts, Newest};

/// The ends of the transcript `last_size_once` tries in turn: the newest reply is nearly always in
/// the first, and a turn that ended in large tool results needs a larger one. A reply older than
/// the last of them counts as none.
const TAILS: [u64; 3] = [32 * 1024, 256 * 1024, 4 * 1024 * 1024];

/// The newest row that says a size, or a compaction (`None`) since.
#[derive(Clone, Default)]
pub(crate) struct SizeFacts {
    newest: Newest<Option<u64>>,
}

impl SizeFacts {
    pub(crate) fn row(&mut self, at: u64, row: &Value) {
        if let Some(size) = size_at(row) {
            self.newest.set(at, size);
        }
    }
}

/// BLOCKING (a `stat`, and a read of the rows added since the last look, shared with the other
/// readings of the history's end). The tokens in the chat's context at its newest reply; `None`
/// when it has none, or compacted or rewound since (a rewound chat keeps the replies it dropped in
/// the file until its next prompt).
pub(crate) fn last_size(transcript: &Path) -> Option<u64> {
    if crate::session_chat_rewind_state::session_chat_pending_rewind(transcript).is_some() {
        return None;
    }
    history_facts(transcript, |facts, window| {
        let window = window.last(TAILS[TAILS.len() - 1]);
        facts.size.newest.get(window).copied().flatten()
    })
    .flatten()
}

/// BLOCKING. `last_size` for a process that asks once, as Claude's own does before a resumed chat
/// starts: the shorter read, with nothing remembered.
pub(crate) fn last_size_once(transcript: &Path) -> Option<u64> {
    if crate::session_chat_rewind_state::session_chat_pending_rewind(transcript).is_some() {
        return None;
    }
    let mut file = std::fs::File::open(transcript).ok()?;
    let length = file.metadata().ok()?.len();
    for tail in TAILS {
        file.seek(SeekFrom::Start(length.saturating_sub(tail)))
            .ok()?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).ok()?;
        let newest = String::from_utf8_lossy(&bytes)
            .lines()
            .rev()
            .find_map(|line| size_at(&serde_json::from_str(line).ok()?));
        if let Some(size) = newest {
            return size;
        }
        if tail >= length {
            break;
        }
    }
    None
}

/// The window a chat of `size` tokens runs in when Claude has not said: 1M when its model asks for
/// it or the chat is already past 200K, otherwise unknown.
pub(crate) fn window_for(size: u64, model: Option<&str>) -> Option<u64> {
    let asked = model.is_some_and(|model| model.trim().to_ascii_lowercase().ends_with("[1m]"));
    (asked || size > 200_000).then_some(1_000_000)
}

/// What one row says: `Some(Some(size))` for a reply of the main chat, `Some(None)` for a
/// compaction, `None` for every other row.
fn size_at(row: &Value) -> Option<Option<u64>> {
    if row["isSidechain"] == true || super::claude_in_place_compaction::is_compaction_row(row) {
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
