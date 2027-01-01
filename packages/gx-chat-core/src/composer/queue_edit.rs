//! Edit on a queued row: take it out of the queue and put its text in the composer.
//!
//! The `removeQueue` action with `edit: true`: remove the row, read what the composer holds right
//! now (`rpc('readNativeComposer')`, which the host answers with the field's text), then put the
//! row's text under it. Two answers; [`advance`] walks them one at a time.
//!
//! CDXC:SessionChat 2026-12-24 WHY: the edit used to queue whatever the chat box held, so it was not lost. A half-typed message then went out to the agent by itself, though its writer had only pressed Edit on another one. The queued words now join the draft, as Unsend's do (queue_take_back.rs).

use serde_json::{json, Value};

use crate::composer::references::renumber_image_references;
use crate::composer::submission::SubmissionMode;
use crate::composer::transcript_menu::append_draft_text;
use crate::effect::Effect;
use crate::state::ChatState;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The step an edit is waiting on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueEditStage {
    /// `await options.remove()`.
    Removing,
    /// `await options.readCurrent()`.
    Reading,
}

/// An edit in flight: the request it waits on, and the text it will put in the composer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueEdit {
    pub request_id: u64,
    pub stage: QueueEditStage,
    /// The row's text as the strip showed it, replaced by the removed row's own text once the
    /// removal answers (`removed?.text ?? options.original`).
    pub text: String,
}

/// Starts an edit on the removal the action just sent.
pub fn begin(state: &mut ChatState, request_id: u64, original: String) {
    state.composer.queue_edit = Some(QueueEdit {
        request_id,
        stage: QueueEditStage::Removing,
        text: original,
    });
}

/// Moves the edit on when `request_id` is the answer it waits on. The removal is
/// also a queue mutation, whose answer `settle_queue_mutation` has already adopted by now.
pub fn advance(state: &mut ChatState, request_id: u64, outcome: &RpcOutcome) -> Vec<Effect> {
    let Some(edit) = state.composer.queue_edit.take() else {
        return Vec::new();
    };
    if edit.request_id != request_id {
        state.composer.queue_edit = Some(edit);
        return Vec::new();
    }
    // A step that fails ends the action, and its failure is already on the error bar.
    let RpcOutcome::Ok { result } = outcome else {
        return match edit.stage {
            // The row is still in the queue.
            QueueEditStage::Removing => Vec::new(),
            QueueEditStage::Reading => vec![give_back(&edit.text)],
        };
    };
    match edit.stage {
        QueueEditStage::Removing => {
            let prompt = result.get("prompt");
            let text = prompt
                .and_then(|prompt| prompt.get("text"))
                .and_then(Value::as_str)
                .map_or(edit.text, str::to_string);
            let mut text = crate::extras::reply_cards::for_editing(state, text);
            // Restore any separate `imagePaths` kept by gxserver on Edit (`keep_for_edit`) as
            // `[Image #N](path)` pills in the chat box, skipping paths already written in `text`.
            let extra_images: Vec<String> = prompt
                .and_then(|prompt| prompt.get("imagePaths"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|path| !path.is_empty() && !text.contains(&format!("]({path})")))
                .map(str::to_string)
                .collect();
            if !extra_images.is_empty() {
                let refs: Vec<&str> = extra_images.iter().map(String::as_str).collect();
                let end = text.encode_utf16().count();
                text = crate::composer::references::insert_path_references(&text, &refs, end, end)
                    .text;
            }
            let request_id = state.core.allocate_request_id();
            state.composer.queue_edit = Some(QueueEdit {
                request_id,
                stage: QueueEditStage::Reading,
                text,
            });
            vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::ReadNativeComposer,
                params: Box::new(json!({})),
            }]
        }
        QueueEditStage::Reading => {
            let current = result.as_str().unwrap_or_default();
            if current.trim().is_empty() {
                return insert(edit.text);
            }
            insert(append_draft_text(
                current,
                &renumber_image_references(current, &edit.text),
            ))
        }
    }
}

/// The removed row's words go into the chat box beside what it holds.
///
/// CDXC:SessionChat 2026-12-24 WHY: once the removal answered, this edit holds the only copy of the message. A later step that failed (the chat box could not be read) used to end the edit and drop it: the row was gone from the queue and its words were nowhere. The chat box still holds its own text then, so the words are merged with it, never written over it.
fn give_back(text: &str) -> Effect {
    crate::composer::send::submission_failed(SubmissionMode::Queue, text)
}

/// `requests.push({kind: 'composer', method: 'insert', params: {content}})`.
fn insert(content: String) -> Vec<Effect> {
    vec![Effect::SetComposerText {
        content,
        caret: None,
        from_history: false,
    }]
}
