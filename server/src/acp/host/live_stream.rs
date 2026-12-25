//! The live message: the time stamps, its size limit and where a part of it ends.

use super::*;

pub(in crate::acp) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(in crate::acp) fn now_iso_rfc3339() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub(in crate::acp) const LIVE_STREAM_MAX_CHARS: usize = 32_768;

pub(in crate::acp) fn append_bounded(buf: &mut String, chunk: &str, max_bytes: usize) {
    if chunk.is_empty() {
        return;
    }
    buf.push_str(chunk);
    if buf.len() > max_bytes {
        let mut cut = buf.len() - max_bytes;
        while cut < buf.len() && !buf.is_char_boundary(cut) {
            cut += 1;
        }
        buf.drain(..cut);
    }
}

/// Ends the live segment a Native driver is streaming: its text and thought, and the times they
/// started, which the chat uses as the segment's id. Takes the driver's state (or its lock guard).
///
/// CDXC:NativeChat 2026-11-28 WHY: issue #791, a Claude Code turn 47 minutes in opened as "one
/// long assistant paragraph" holding all 66 text segments run together, then redrew into the
/// normal view once the transcript loaded. Every driver appended each text delta of the turn to
/// one buffer and only cleared it when the turn ended, so the live message was the whole turn, and
/// a non-empty buffer also outranked the running tool in the live activity. The live message is
/// the segment being written now: each driver ends it where the agent starts a new message or a
/// tool call, and the transcript holds everything before it.
macro_rules! end_live_segment {
    ($state:expr) => {{
        let state = &mut *$state;
        state.live_stream_text.clear();
        state.live_stream_started_at = None;
        state.live_thought_text.clear();
        state.live_thought_started_at = None;
    }};
}
pub(crate) use end_live_segment;
