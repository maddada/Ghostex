//! Ghostex's own prompt queue and the cross-client draft it shares a wire field with.
//!
//! Port of `packages/shared/session-chat-controller/queue.ts`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::transcript::reference_words::reference_words;

/// How many rows the strip shows before it scrolls.
///
/// The composer must stay the dominant thing in the footer, so a long queue scrolls rather than
/// pushing the input off the pane.
pub const QUEUE_VISIBLE_ROWS: usize = 5;

/// Long-press duration that turns a Send tap into a queue.
pub const QUEUE_LONG_PRESS_MS: u64 = 500;

/// An identity stays stable across edits; revisions include deletions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftVersion {
    pub draft_id: String,
    pub revision: i64,
}

/// The unsent composer text as gxserver holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedDraft {
    /// Text remains recoverable while the terminal owns editing it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_drafts: Option<Vec<DeliveredDraft>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<DraftVersion>,
    /// Durable receipts, retained even after a subsequent draft is saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumed_drafts: Option<Vec<DraftVersion>>,
    pub content: String,
    /// ISO-8601 millis for display and legacy caches; version orders edits within an identity.
    pub updated_at: String,
    /// Opaque per-client id of the writer, so a client can ignore its own echo.
    pub origin_client_id: String,
}

/// One prompt gxserver already delivered, so the sent-history import runs once.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeliveredDraft {
    pub id: String,
    pub project_id: String,
    pub session_id: String,
    pub text: String,
    pub delivered_at: String,
}

/// A row is one line. Show the first line that has any content: a prompt that opens with a blank
/// line, a heading, or a fenced block would otherwise render an empty row and look broken.
/// A message from another agent names its sender and shows the body instead of its header line.
/// Pictures and links read as their labels; the popup a click opens shows the picture itself
/// (`queue_row_detail_markdown`).
pub fn queue_row_preview(text: &str) -> String {
    if let Some(message) = crate::transcript::agent_message::parse_inter_agent_message(text) {
        return format!(
            "From {}: {}",
            message.agent_name,
            first_content_line(&reference_words(&message.body))
        );
    }
    first_content_line(&reference_words(text))
}

/// Most lines of a queued message its row's tooltip quotes.
const QUEUE_ROW_FULL_TEXT_MAX_LINES: usize = 24;
/// Most characters of a queued message its row's tooltip quotes.
const QUEUE_ROW_FULL_TEXT_MAX_CHARS: usize = 2000;

/// What a queued message with more than one line adds to its one-line row: the "+N lines" count
/// and the whole message for the row's tooltip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueRowMore {
    /// "+1 line", "+4 lines": the lines with content after the one the row shows.
    pub label: String,
    /// The message (a message from another agent: its body) with its blank-line runs folded to
    /// one, cut at [`QUEUE_ROW_FULL_TEXT_MAX_LINES`] lines or [`QUEUE_ROW_FULL_TEXT_MAX_CHARS`].
    pub full_text: String,
}

/// CDXC:SessionChat 2026-11-25 DECISION:
/// User (Q4866, "line count"): a queued message of several lines showed only its first line, with
/// no sign that more was there. The row keeps its one line and adds a "+N lines" count, and the
/// whole message shows on hover (a press on the phone, as the status chip's sentence does). Both
/// renderers read these words from the core so the desktop and the phone never count apart.
/// `None` for a message of one line.
pub fn queue_row_more(text: &str) -> Option<QueueRowMore> {
    let body = match crate::transcript::agent_message::parse_inter_agent_message(text) {
        Some(message) => message.body,
        None => text.to_string(),
    };
    // The hover text is plain words, as the row is (`reference_words`).
    let body = reference_words(&body).into_owned();
    let more = body
        .split('\n')
        .filter(|line| !line.trim().is_empty())
        .count();
    let more = more.checked_sub(1).filter(|more| *more > 0)?;
    let mut lines: Vec<&str> = Vec::new();
    let mut cut = false;
    for line in body.trim().split('\n').map(str::trim_end) {
        if line.is_empty() && lines.last().is_some_and(|last| last.is_empty()) {
            continue;
        }
        if lines.len() == QUEUE_ROW_FULL_TEXT_MAX_LINES {
            cut = true;
            break;
        }
        lines.push(line);
    }
    let mut full_text = lines.join("\n");
    if full_text.chars().count() > QUEUE_ROW_FULL_TEXT_MAX_CHARS {
        full_text = full_text
            .chars()
            .take(QUEUE_ROW_FULL_TEXT_MAX_CHARS)
            .collect::<String>()
            .trim_end()
            .to_string();
        cut = true;
    }
    if cut {
        full_text.push('\u{2026}');
    }
    Some(QueueRowMore {
        label: if more == 1 {
            "+1 line".to_string()
        } else {
            format!("+{more} lines")
        },
        full_text,
    })
}

/// CDXC:SessionChat 2026-11-29 DECISION:
/// User (Q5373, picked "count chip"): a queued message with pictures shows a small chip in its row,
/// a picture icon and the count, no thumbnails. And "clicking on anywhere in the queued message
/// line we should see a pop up like this one [the to-do's detail panel] but it should show the
/// queued prompt text and the images like we show them in the chat box". These are the chip's words
/// and the popup's pictures, in the shape the chat box's own tiles read (`{transport: "read",
/// path, label, alt}`, desktop native_chat/attachment_previews.rs), so a tap opens the viewer the
/// same way. The desktop's popup is the to-do panel (native_chat/dock_ask_modal.rs), the phone's
/// the to-do sheet (WorkCards.tsx `DockRow`), both through QueueList.tsx / queue.rs.
pub fn queue_row_pictures(image_paths: &[String]) -> (Vec<Value>, String) {
    let images: Vec<Value> = image_paths
        .iter()
        .map(|path| {
            let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
            // The queue names its copies `<n>-<original name>` (session_chat_queue_attachments.rs).
            let label = name
                .split_once('-')
                .filter(|(index, rest)| {
                    !rest.is_empty() && index.chars().all(|c| c.is_ascii_digit())
                })
                .map(|(_, rest)| rest)
                .unwrap_or(name);
            serde_json::json!({
                "transport": "read",
                "path": path,
                "label": label,
                "alt": "Queued picture",
            })
        })
        .collect();
    let label = match images.len() {
        0 => String::new(),
        1 => "1 picture".to_string(),
        count => format!("{count} pictures"),
    };
    (images, label)
}

/// The popup's title and the whole message it shows: a message from another agent names its
/// sender and shows its body without the header line, as its row does.
pub fn queue_row_detail(text: &str) -> (String, String) {
    match crate::transcript::agent_message::parse_inter_agent_message(text) {
        Some(message) => (
            format!("Queued message from {}", message.agent_name),
            message.body.trim().to_string(),
        ),
        None => ("Queued message".to_string(), text.trim().to_string()),
    }
}

/// CDXC:SessionChat 2026-12-05 DECISION:
/// User: "please show thumbnail here for image when i look at queued message". The popup showed a
/// picture written into the message (`[Image #1](path)`, how the chat box sends a pasted picture)
/// as a blue "Image #1" link. Its words are now marked exactly as a sent prompt's bubble marks them
/// (`transcript/presentation.rs`), so both renderers draw each such picture as the sent message's
/// own thumbnail, in place of the link, opening the viewer on a click. Returns the marked text and
/// its reference pills (`markdownReferences`).
pub fn queue_row_detail_markdown(detail_text: &str) -> (String, Vec<Value>) {
    if detail_text.trim().is_empty() {
        return (String::new(), Vec::new());
    }
    let marked = crate::transcript::native_markdown::without_question_forms(
        crate::transcript::native_markdown::native_markdown_with_mentions(
            &crate::transcript::line_breaks::user_line_breaks(detail_text),
            true,
            &[],
        ),
    );
    let references = crate::transcript::markdown_links::markdown_references(&marked);
    (marked, references)
}

/// `images` without the pictures the marked words already draw: a tile whose file the text names
/// (the queue's copy keeps the original's name after its `<n>-`, `queue_row_pictures`) would show
/// the same picture twice.
pub fn queue_row_pictures_not_in_text(images: Vec<Value>, marked: &str) -> Vec<Value> {
    let written: Vec<String> = crate::transcript::pictures::marked_pictures(marked)
        .iter()
        .filter_map(|picture| picture.get("path").and_then(Value::as_str))
        .map(|path| path.rsplit(['/', '\\']).next().unwrap_or(path).to_string())
        .filter(|name| !name.is_empty())
        .collect();
    if written.is_empty() {
        return images;
    }
    images
        .into_iter()
        .filter(|image| {
            let label = image.get("label").and_then(Value::as_str).unwrap_or("");
            !written.iter().any(|name| name == label)
        })
        .collect()
}

fn first_content_line(text: &str) -> String {
    for line in text.split('\n') {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    text.trim().to_string()
}

/// A `sending` row is being delivered by the server scheduler right now. Editing, reordering or
/// deleting it would race the send, so every row control is refused on it.
pub fn is_queue_row_busy(state: &str) -> bool {
    state == "sending"
}

/// Optimistic reorder: the strip shows the new order on drop, and the authoritative queue from the
/// mutation's answer replaces it a moment later. Out-of-range indexes return the list untouched
/// rather than failing, because a drop can resolve against a row a state frame just removed.
pub fn move_queue_row<T: Clone>(queue: &[T], from_index: isize, to_index: isize) -> Vec<T> {
    let mut next = queue.to_vec();
    let length = next.len() as isize;
    if from_index == to_index
        || from_index < 0
        || from_index >= length
        || to_index < 0
        || to_index >= length
    {
        return next;
    }
    let moved = next.remove(from_index as usize);
    next.insert(to_index as usize, moved);
    next
}

/// Whether a row is paused, and whether gxserver has not answered for it yet.
pub type QueueRowKind = (bool, bool);

pub fn queue_row_kind(id: &str, paused: bool) -> QueueRowKind {
    let arriving = id.starts_with(crate::composer::document::QUEUEING_PROMPT_ID_PREFIX);
    (paused, arriving)
}

/// The place a row dragged from `from` to `to` drops into. gxserver keeps paused rows under the
/// others whatever order a client sends (`reorder_queue`), and rows it has not answered for yet
/// stay last, so a row stays among its own kind: past that it would only jump back.
pub fn queue_drop_place(kinds: &[QueueRowKind], from: usize, to: usize) -> usize {
    let Some(kind) = kinds.get(from) else {
        return from;
    };
    let same = |row: &&QueueRowKind| *row == kind;
    let above = kinds[..from].iter().rev().take_while(same).count();
    let below = kinds[from + 1..].iter().take_while(same).count();
    to.clamp(from - above, from + below)
}

/// The row that goes out next: gxserver's `deliverable_head` (server/src/session_chat_queue.rs),
/// read from what it says of each row. `None` while every one is paused, not sent or held back.
/// One difference: gxserver also passes over a suggestion while its Undo is offered (`is_held`, at
/// most a minute), which is not in what it sends, so such a row can be called next until then.
pub fn next_in_queue(rows: &[crate::document::QueuedPrompt]) -> Option<usize> {
    use crate::composer::queue_press::BEHIND_FAILED_WAIT_LABEL;
    rows.iter().position(|row| {
        row.paused.value() != Some(&true)
            && row.state != "failed"
            && row.wait_label.value().map(String::as_str) != Some(BEHIND_FAILED_WAIT_LABEL)
    })
}

/// What the line of the message that goes out next says at its right: the reason it waits, unless
/// that is only the turn it is queued behind, which is true of nearly every queue. The popup names
/// that one too.
pub fn next_status(row: &crate::document::QueuedPrompt) -> String {
    use crate::composer::queue_press::{SETTLING_WAIT_LABEL, WORKING_WAIT_LABEL};
    match row.wait_label.value().map(|label| label.trim()) {
        Some(label) if label != WORKING_WAIT_LABEL && label != SETTLING_WAIT_LABEL => {
            label.to_string()
        }
        _ => String::new(),
    }
}

/// Both capability gates in one place: the daemon must have reported a `queue` array AND this
/// host's transport must implement the method. Anything false hides that control outright instead
/// of offering a button that 404s or silently does nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransportQueueMethods {
    pub queue_prompt: bool,
    pub update_queued_prompt: bool,
    pub remove_queued_prompt: bool,
    pub reorder_queue: bool,
    pub send_queued_prompt: bool,
    pub set_draft: bool,
}

/// Every endpoint present, which is what `startController`'s transport defined
/// (`native-host.ts`). A host whose transport is narrower clears the ones it cannot serve; the
/// desktop's serves all six.
impl Default for TransportQueueMethods {
    fn default() -> Self {
        Self {
            queue_prompt: true,
            update_queued_prompt: true,
            remove_queued_prompt: true,
            reorder_queue: true,
            send_queued_prompt: true,
            set_draft: true,
        }
    }
}

/// The capability block the document carries.
pub fn queue_capabilities(
    daemon_supports_queue: bool,
    transport: &TransportQueueMethods,
) -> crate::document::QueueCapabilities {
    let gate = |method: bool| daemon_supports_queue && method;
    crate::document::QueueCapabilities {
        // Editing a row is a remove plus a re-queue, so it needs both endpoints.
        can_edit: gate(transport.remove_queued_prompt) && gate(transport.queue_prompt),
        can_queue: gate(transport.queue_prompt),
        // Filled by `composer::document::queue` from `SessionState::queue_paused`.
        can_stash: false,
        can_remove: gate(transport.remove_queued_prompt),
        can_reorder: gate(transport.reorder_queue),
        can_retry: gate(transport.update_queued_prompt),
        can_send_now: gate(transport.send_queued_prompt),
        // Draft sync is independent of the queue: a daemon can carry drafts while this host has no
        // queue endpoints, and neither hides anything.
        can_sync_draft: transport.set_draft,
        supported: daemon_supports_queue,
    }
}

/// ISO-8601 millis ordering. Unparseable input never counts as newer.
pub fn is_newer_draft_stamp(candidate: &str, reference: Option<&str>) -> bool {
    let Some(at) = parse_iso_millis(candidate) else {
        return false;
    };
    let Some(reference) = reference else {
        return true;
    };
    match parse_iso_millis(reference) {
        None => true,
        Some(reference_at) => at > reference_at,
    }
}

/// `Date.parse` for the ISO-8601 stamps gxserver writes, in whole milliseconds.
///
/// One rule for the whole crate since 2026-09-22 (`crate::jstime`). This copy accepted hour 99,
/// which silently won the "is this draft newer" comparison; the shared one answers `None`, which
/// is what `Number.isNaN(Date.parse(...))` means at every call site here.
pub fn parse_iso_millis(value: &str) -> Option<i64> {
    crate::jstime::parse_iso_millis_utc(value).map(|millis| millis as i64)
}

/// Whether the saved-draft bar should offer `incoming`.
///
/// Deliberately conservative: a draft this client wrote is its own echo and never offered;
/// identical content is nothing to offer; and an EMPTY incoming draft is never offered, because
/// "Use" on it would clear the local composer, the exact clobber the whole bar exists to prevent.
/// The caller never applies the result on its own: the bar is shown and the user presses Use.
pub fn should_offer_draft(
    incoming: Option<&SyncedDraft>,
    client_id: &str,
    last_handled_updated_at: Option<&str>,
    composer_text: &str,
    local_version: Option<&DraftVersion>,
) -> bool {
    let Some(incoming) = incoming else {
        return false;
    };
    if incoming.parked == Some(true) || incoming.origin_client_id == client_id {
        return false;
    }
    if let Some(version) = &incoming.version {
        let local_is_current = local_version.is_some_and(|local| {
            local.draft_id == version.draft_id && local.revision >= version.revision
        });
        let consumed = incoming.consumed_drafts.as_ref().is_some_and(|receipts| {
            receipts.iter().any(|receipt| {
                receipt.draft_id == version.draft_id && receipt.revision >= version.revision
            })
        });
        if local_is_current || consumed {
            return false;
        }
    }
    if incoming.content == composer_text || incoming.content.trim().is_empty() {
        return false;
    }
    is_newer_draft_stamp(&incoming.updated_at, last_handled_updated_at)
}

/// Receipts are monotonic even when an older save response follows a newer frame.
pub fn merge_draft_state(current: Option<&SyncedDraft>, incoming: &SyncedDraft) -> SyncedDraft {
    let mut consumed: Vec<(String, i64)> = Vec::new();
    for receipt in current
        .and_then(|draft| draft.consumed_drafts.as_ref())
        .into_iter()
        .flatten()
        .chain(incoming.consumed_drafts.iter().flatten())
    {
        match consumed
            .iter_mut()
            .find(|(draft_id, _)| *draft_id == receipt.draft_id)
        {
            Some(slot) => slot.1 = slot.1.max(receipt.revision),
            None => consumed.push((receipt.draft_id.clone(), receipt.revision.max(0))),
        }
    }
    let keep_current = match (
        current.and_then(|draft| draft.version.as_ref()),
        incoming.version.as_ref(),
    ) {
        (Some(mine), Some(theirs)) => {
            mine.draft_id == theirs.draft_id && mine.revision > theirs.revision
        }
        _ => false,
    };
    let body = if keep_current {
        current.expect("keep_current implies a current draft")
    } else {
        incoming
    };
    let retired = body.version.as_ref().is_some_and(|version| {
        consumed
            .iter()
            .find(|(draft_id, _)| *draft_id == version.draft_id)
            .map(|(_, revision)| *revision)
            .unwrap_or(0)
            >= version.revision
    });
    let mut delivered: Vec<DeliveredDraft> = Vec::new();
    for receipt in current
        .and_then(|draft| draft.delivered_drafts.as_ref())
        .into_iter()
        .flatten()
        .chain(incoming.delivered_drafts.iter().flatten())
    {
        match delivered.iter_mut().find(|held| held.id == receipt.id) {
            Some(slot) => *slot = receipt.clone(),
            None => delivered.push(receipt.clone()),
        }
    }
    delivered.sort_by(|left, right| {
        right
            .delivered_at
            .cmp(&left.delivered_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    delivered.truncate(50);
    SyncedDraft {
        content: if retired {
            String::new()
        } else {
            body.content.clone()
        },
        consumed_drafts: Some(
            consumed
                .into_iter()
                .map(|(draft_id, revision)| DraftVersion { draft_id, revision })
                .collect(),
        ),
        delivered_drafts: Some(delivered),
        ..body.clone()
    }
}
