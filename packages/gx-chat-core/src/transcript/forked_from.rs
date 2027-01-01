//! The "Forked from <chat>" line of a forked chat, at the point it was forked.
//!
//! CDXC:SessionFork 2026-11-28 DECISION:
//! User (Q5389, "Yes, build the Forked from line like this"): a forked chat shows a "Forked from <source chat>" line where the fork happened, in the divider style of the chat's "Agent was interrupted" marker, and clicking the source chat's name opens it. A chat forked before any message shows the line at the top. gxserver names the source and the fork's time (`forkedFrom` of `/api/sessionForkBranches`, server/src/presentation/fork_branches.rs); the row is placed here by time like an agent restart (`agent_restarts.rs`), and the renderers draw the `forked-from` system card (apps/desktop/src/app/native_chat/system_cards.rs, apps/mobile/app/src/chat/native/transcript/SystemRows.tsx).

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::{ChatRow, ChatState};
use crate::transcript::foreign::FORK_BOUNDARY_ID_PREFIX;

/// The id prefix of the line's row.
pub const FORKED_FROM_ID_PREFIX: &str = "forked-from:";

/// The row's `customMessage.customType`, which carries the card the renderers draw.
const FORKED_FROM_CUSTOM_TYPE: &str = "ghostex-forked-from";

/// The words before the source chat's name.
pub const FORKED_FROM_LEAD: &str = "Forked from";

/// The source chat as gxserver names it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForkedFrom {
    pub project_id: String,
    pub session_id: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub lifecycle_state: String,
    /// Epoch ms the fork was made: what came with it is older, what was said after it is newer.
    pub forked_at_ms: i64,
}

/// Everything the line's placement depends on, kept in the composition's keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForkedFromMark {
    pub source: ForkedFrom,
    /// No older history is left to load, so a fork older than every row shown sits at the top.
    pub history_start: bool,
    /// The stitched Codex divider at this same seam, which the line stands in for.
    pub replaces_boundary: Option<String>,
}

/// The mark for this chat, or nothing while the source is unknown.
pub fn forked_from_mark(state: &ChatState) -> Option<ForkedFromMark> {
    let fork = &state.pickers.fork_branches;
    let source = fork.forked_from.clone()?;
    let replaces_boundary = fork
        .branches
        .iter()
        .find(|branch| branch.current)
        .and_then(|branch| branch.agent_session_id.as_deref())
        .map(|id| format!("{FORK_BOUNDARY_ID_PREFIX}{id}"));
    Some(ForkedFromMark {
        source,
        history_start: !state.messages.has_more,
        replaces_boundary,
    })
}

/// The source chat named in `forkedFrom`, or nothing when the answer has none.
pub fn parse_forked_from(result: &Value) -> Option<ForkedFrom> {
    let source: ForkedFrom = serde_json::from_value(result.get("forkedFrom")?.clone()).ok()?;
    (!source.project_id.trim().is_empty() && !source.session_id.trim().is_empty()).then_some(source)
}

/// `transcript` with the line before the first row written after the fork. A fork older than
/// every row shown goes at the top only once the history's start is loaded; until then the seam is
/// in history not read yet. An empty transcript shows no line, so it never stands alone while the
/// chat is still loading.
pub fn with_forked_from_row(
    transcript: Vec<ChatRow>,
    mark: Option<&ForkedFromMark>,
) -> Vec<ChatRow> {
    let Some(mark) = mark else {
        return transcript;
    };
    let mut transcript = transcript;
    if let Some(boundary) = mark.replaces_boundary.as_deref() {
        transcript.retain(|row| row.id != boundary);
    }
    if transcript.is_empty() {
        return transcript;
    }
    let at = mark.source.forked_at_ms;
    let first_at = transcript.iter().find_map(|row| row.timestamp);
    if first_at.is_some_and(|first| first > at) && !mark.history_start {
        return transcript;
    }
    let index = transcript
        .iter()
        .position(|row| row.timestamp.is_some_and(|time| time > at))
        .unwrap_or(transcript.len());
    transcript.insert(index, forked_from_row(&mark.source));
    transcript
}

/// The source chat's name, as the line shows it.
fn source_title(source: &ForkedFrom) -> String {
    let title = source.title.trim();
    if title.is_empty() {
        "Untitled session".to_string()
    } else {
        title.to_string()
    }
}

fn forked_from_row(source: &ForkedFrom) -> ChatRow {
    let title = source_title(source);
    std::sync::Arc::new(ChatMessage {
        id: format!("{FORKED_FROM_ID_PREFIX}{}", source.session_id),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: format!("{FORKED_FROM_LEAD} {title}"),
        }],
        async_questions: None,
        timestamp: Some(source.forked_at_ms),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: Some(CustomMessage {
            custom_type: FORKED_FROM_CUSTOM_TYPE.to_string(),
            details: Some(json!({
                "title": title,
                // The branch menu's own command (`menus/picker/fork_branches.rs`): the hosts wake
                // a stopped source before opening it.
                "command": {
                    "type": "selectForkBranch",
                    "projectId": source.project_id,
                    "sessionId": source.session_id,
                    "lifecycleState": source.lifecycle_state,
                },
            })),
        }),
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}

/// The line's row, which stands between two turns (`noise::is_turn_seam`) rather than folding into
/// the work of the turn before the fork.
pub fn is_forked_from_row(message: &ChatMessage) -> bool {
    message.role == ChatRole::System
        && message.id.starts_with(FORKED_FROM_ID_PREFIX)
        && message
            .custom_message
            .as_ref()
            .is_some_and(|custom| custom.custom_type == FORKED_FROM_CUSTOM_TYPE)
}

/// The `forked-from` system card of the line's row, or nothing for any other row.
pub fn forked_from_card(message: &ChatMessage) -> Option<Value> {
    if !message.id.starts_with(FORKED_FROM_ID_PREFIX) {
        return None;
    }
    let custom = message.custom_message.as_ref()?;
    if custom.custom_type != FORKED_FROM_CUSTOM_TYPE {
        return None;
    }
    let details = custom.details.as_ref()?;
    Some(json!({
        "kind": "forked-from",
        "lead": FORKED_FROM_LEAD,
        "title": details["title"],
        "command": details["command"],
    }))
}
