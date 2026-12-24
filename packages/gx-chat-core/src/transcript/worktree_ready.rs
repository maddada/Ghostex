//! The "Worktree ready from main in 27 s" line at the top of a chat that started in a new
//! worktree, which opens to the setup steps it took.
//!
//! CDXC:Worktrees 2026-12-03 DECISION:
//! User (Q5904, "One line stays"): once setup works, one line stays at the top of the new chat as a
//! record of how long setup took, and clicking it shows the steps again. gxserver keeps the record
//! on the session (`runtimeSettings.worktreeSetup`, server/worktree_ops/draft_move_steps.rs
//! `ready_record`) and hands it with the chat's fork family (`worktreeSetup` of
//! `/api/sessionForkBranches`), read once per chat like the "Forked from" line
//! (`forked_from.rs`). The line sits at the top, so it shows once the history's start is loaded;
//! the renderers draw the `worktree-ready` system card (apps/desktop/src/app/native_chat/system_cards.rs).

use ghostex_gx_protocol::{ChatBlock, ChatMessage, ChatRole, ChatSource, CustomMessage};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::state::{ChatRow, ChatState};

/// The id prefix of the line's row.
pub const WORKTREE_READY_ID_PREFIX: &str = "worktree-ready:";

/// The row's `customMessage.customType`, which carries the card the renderers draw.
const WORKTREE_READY_CUSTOM_TYPE: &str = "ghostex-worktree-ready";

/// One setup step as the record keeps it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ReadyStep {
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub seconds: Option<f64>,
}

/// The record gxserver keeps of a finished worktree setup.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorktreeReady {
    pub label: String,
    /// Epoch ms setup finished, the row's time.
    #[serde(default)]
    pub ready_at_ms: i64,
    #[serde(default)]
    pub steps: Vec<ReadyStep>,
}

/// Everything the line's placement depends on, kept in the composition's keys.
#[derive(Clone, Debug, PartialEq)]
pub struct WorktreeReadyMark {
    pub ready: WorktreeReady,
    /// No older history is left to load, so the top of what is shown is the chat's top.
    pub history_start: bool,
}

/// The mark for this chat, or nothing for a chat that did not start in a new worktree.
pub fn worktree_ready_mark(state: &ChatState) -> Option<WorktreeReadyMark> {
    let ready = state.pickers.fork_branches.worktree_ready.clone()?;
    Some(WorktreeReadyMark {
        ready,
        history_start: !state.messages.has_more,
    })
}

/// The record in a `/api/sessionForkBranches` answer, or nothing when it has none.
pub fn parse_worktree_ready(result: &Value) -> Option<WorktreeReady> {
    let ready: WorktreeReady = serde_json::from_value(result.get("worktreeSetup")?.clone()).ok()?;
    (!ready.label.trim().is_empty()).then_some(ready)
}

/// `transcript` with the line on top, once the history's start is loaded. An empty transcript
/// shows no line, so it never stands alone while the chat is still loading.
pub fn with_worktree_ready_row(
    transcript: Vec<ChatRow>,
    mark: Option<&WorktreeReadyMark>,
) -> Vec<ChatRow> {
    let Some(mark) = mark.filter(|mark| mark.history_start) else {
        return transcript;
    };
    if transcript.is_empty() {
        return transcript;
    }
    let mut transcript = transcript;
    transcript.insert(0, worktree_ready_row(&mark.ready));
    transcript
}

fn worktree_ready_row(ready: &WorktreeReady) -> ChatRow {
    let steps: Vec<Value> = ready
        .steps
        .iter()
        .map(|step| json!({ "label": step.label, "seconds": step.seconds }))
        .collect();
    std::sync::Arc::new(ChatMessage {
        id: format!("{WORKTREE_READY_ID_PREFIX}{}", ready.ready_at_ms),
        role: ChatRole::System,
        blocks: vec![ChatBlock::Text {
            text: ready.label.clone(),
        }],
        async_questions: None,
        timestamp: (ready.ready_at_ms > 0).then_some(ready.ready_at_ms),
        source: ChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        queued: false,
        deferred_work: None,
        startup_delivery: None,
        api_error: None,
        mention_paths: None,
        custom_message: Some(CustomMessage {
            custom_type: WORKTREE_READY_CUSTOM_TYPE.to_string(),
            details: Some(json!({ "label": ready.label, "steps": steps })),
        }),
        message_number: None,
        message_ref: None,
        held_notes: None,
        user_wrote: false,
        compaction: None,
    })
}

/// The line's row, which stands on its own rather than folding into a turn's work.
pub fn is_worktree_ready_row(message: &ChatMessage) -> bool {
    message.role == ChatRole::System
        && message.id.starts_with(WORKTREE_READY_ID_PREFIX)
        && message
            .custom_message
            .as_ref()
            .is_some_and(|custom| custom.custom_type == WORKTREE_READY_CUSTOM_TYPE)
}

/// The `worktree-ready` system card of the line's row, or nothing for any other row.
pub fn worktree_ready_card(message: &ChatMessage) -> Option<Value> {
    if !is_worktree_ready_row(message) {
        return None;
    }
    let details = message.custom_message.as_ref()?.details.as_ref()?;
    Some(json!({
        "kind": "worktree-ready",
        "label": details["label"],
        "steps": details["steps"],
    }))
}
