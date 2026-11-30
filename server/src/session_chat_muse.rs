//! Reads the chat transcript a Native Muse Code session writes (`acp/driver_muse/mirror.rs`): one
//! serialized chat row per line, plus `museLifecycle` lines for a turn's start and end.

use serde_json::Value;

use crate::session_chat::{SessionChatMessage, SessionChatTurnLifecycle};

pub(crate) fn decode_line(line: &str, _: &str) -> Option<SessionChatMessage> {
    serde_json::from_str(line).ok()
}

pub(crate) fn decode_lifecycle(line: &str, _: &str) -> Option<SessionChatTurnLifecycle> {
    serde_json::from_value(serde_json::from_str::<Value>(line).ok()?["museLifecycle"].clone()).ok()
}
