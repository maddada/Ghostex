//! Decodes the mirror `ghostex acp-host` writes for Native ACP agents without a transcript of
//! their own (Kiro, fx, a saved local ACP command; `acp/acp_mirror.rs`). The rows have the
//! Freebuff mirror's shape, so its decoders read them:
//!
//! ```text
//! {"kind":"message","role":"user"|"assistant"|"reasoning"|"system","id":…,"text":…,"turnId":…,"timestamp":…}
//! {"kind":"tool","id":"acp-tool:<toolCallId>","name":"Bash","input":{…},"output":…,"isError":false,"turnId":…,"timestamp":…}
//! {"kind":"lifecycle","state":"working"|"completed"|"interrupted","turnId":…,"timestamp":…}
//! ```

use crate::session_chat::*;

pub fn decode_acp_transcript_line(line: &str, fallback_id: &str) -> Option<SessionChatMessage> {
    crate::session_chat_decode_freebuff::decode_freebuff_transcript_line(line, fallback_id)
}

pub fn decode_acp_turn_lifecycle(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    crate::session_chat_decode_freebuff::decode_freebuff_turn_lifecycle(line, fallback_id)
}
