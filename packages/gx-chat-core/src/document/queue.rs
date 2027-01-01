//! Ghostex's own prompt queue: the rows the agent has not seen yet.

use ghostex_gx_protocol::Tri;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The queue as the renderer draws it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Queue {
    pub capabilities: QueueCapabilities,
    /// Authoritative order, head first. Empty while supported but nothing waits.
    pub prompts: Vec<QueuedPrompt>,
}

/// What this daemon supports.
///
/// `supported` is false until a read or a frame CARRIES a queue field; that presence, even as an
/// empty list, is the capability probe. Every control hides rather than calling an endpoint that
/// would answer 404.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueCapabilities {
    pub supported: bool,
    pub can_queue: bool,
    /// True when gxserver can queue a message directly as paused (Stash, Q3826), even while idle.
    #[serde(default)]
    pub can_stash: bool,
    pub can_edit: bool,
    pub can_remove: bool,
    pub can_reorder: bool,
    pub can_retry: bool,
    pub can_send_now: bool,
    pub can_sync_draft: bool,
}

/// One queued prompt row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedPrompt {
    pub id: String,
    /// What a renderer knows the row by: the same from the frame a message is queued in to its last,
    /// while `id` changes when gxserver's row takes the place of the one drawn at Enter.
    #[serde(default)]
    pub key: String,
    /// The `sendRequestId` the message was queued under, on a row gxserver took lately. Absent from
    /// a gxserver older than it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub send_request_id: String,
    /// gxserver has not answered for the row yet. Its buttons work all the same
    /// (`composer/queue_early.rs`); it can't be dragged.
    #[serde(default)]
    pub arriving: bool,
    /// A normal send held during startup, which is drawn in the transcript rather than above the
    /// composer.
    ///
    /// CDXC:SessionChat 2026-09-11 DECISION:
    /// Normal sends held during startup appear only in the transcript, including after reopening
    /// or switching devices. Explicitly queued prompts stay above the composer.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub startup_send: Tri<bool>,
    pub text: String,
    /// `queued`, `sending`, `failed`.
    pub state: String,
    /// Set only when `state` is `failed`: why the delivery attempt failed.
    ///
    /// Spelled `errorMessage`, which is the wire name `session-chat-queue.ts` defines and the name
    /// `apps/desktop/src/app/native_chat/queue.rs` reads.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub error_message: Tri<String>,
    /// Why gxserver still holds a waiting row, in the user's words, once it has waited about a
    /// minute (server/src/session_chat_queue_runtime/wait_reason.rs); both renderers show it in
    /// the tooltip of the row's status chip.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub wait_reason: Tri<String>,
    /// The status chip's few words for `wait_reason`, worded by gxserver beside the sentence so
    /// the desktop and the phone never differ. Absent from a gxserver older than the chip, whose
    /// rows the renderers label "Waiting".
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub wait_label: Tri<String>,
    pub created_at: String,
    pub updated_at: String,
    /// The single line the row shows, projected so both renderers clip identically.
    #[serde(default)]
    pub preview: String,
    /// "+4 lines" beside the preview of a message with more lines than it shows; empty for one
    /// line (`composer::queue::queue_row_more`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub more_lines: String,
    /// The whole message the row's tooltip shows (a press on the phone), set with `more_lines`, or
    /// every title of an entry of suggestions, which needs no count beside it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub full_text: String,
    /// The queue's own copies of the message's pictures (server/src/session_chat_queue_attachments.rs).
    /// Absent from a gxserver older than picture queueing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub image_paths: Vec<String>,
    /// `image_paths` in the shape the chat box's picture tiles and the viewer read
    /// (`composer::queue::queue_row_pictures`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Value>,
    /// "1 picture", "3 pictures": the words of the row's picture chip; empty without pictures.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pictures_label: String,
    /// The popup a click on the row opens: its title and the whole message
    /// (`composer::queue::queue_row_detail`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail_title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail_text: String,
    /// `detail_text` marked as a sent prompt's bubble is, so a picture written into it
    /// (`[Image #1](path)`) draws as its thumbnail (`composer::queue::queue_row_detail_markdown`).
    /// Absent from a core older than it, whose renderers fall back to `detail_text`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail_markdown: String,
    /// `detail_markdown`'s reference pills, the shape a message's `markdownReferences` has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detail_references: Vec<Value>,
    /// The popup's picture tiles: `images` without those `detail_markdown` already draws
    /// (`composer::queue::queue_row_pictures_not_in_text`), so no picture shows twice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub detail_images: Vec<Value>,
    /// The row is mid-flight, so its controls are held.
    #[serde(default)]
    pub busy: bool,
    /// The user paused it: it stays at the bottom of the queue and never sends on its own
    /// (server/src/session_chat_queue.rs `deliverable_head`). Absent from a gxserver that can't
    /// pause rows.
    #[serde(default, skip_serializing_if = "Tri::is_absent")]
    pub paused: Tri<bool>,
    /// Whether the row offers Pause or Resume (`composer::document::queue`): its gxserver can
    /// pause rows, this host can update one, and the row is not mid-flight.
    #[serde(default)]
    pub can_pause: bool,
    /// The message that goes out next, or is on its way: the one that stands at the top of the
    /// chat box (`composer::queue::next_in_queue`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub next: bool,
    /// Why that message waits, for its line (`composer::queue::next_status`); empty while it only
    /// waits for the turn to end, and on every other row.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub next_status: String,
    /// What an entry of queued suggestions holds, one `{id, title, suggestionType: {id, word,
    /// icon}, takeBack: {label, command}}` each (`extras::suggestion_queue`); empty for a message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggestions: Vec<Value>,
    /// What the row's Delete is called when it is not one: an entry's "Take back".
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub remove_label: String,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, Value>,
}
