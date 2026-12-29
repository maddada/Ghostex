use base64::{engine::general_purpose::STANDARD as BASE64_STANDARD, Engine as _};
use serde_json::{Map, Value};

use crate::acp::claude_in_place_compaction::{is_repeated_row, is_summary_row};
use crate::session_chat::*;

fn is_tool_result_block(block: &SessionChatBlock) -> bool {
    matches!(block, SessionChatBlock::ToolResult { .. })
}

// ---------------------------------------------------------------------------
// Shared block mapping (upstream chat spec §2.1)
// ---------------------------------------------------------------------------

pub(crate) fn claude_content_blocks(content: Option<&Value>) -> Vec<SessionChatBlock> {
    match content {
        Some(Value::String(text)) => {
            if text.trim().is_empty() {
                Vec::new()
            } else {
                // NOTE: emits UNTRIMMED text, matching the upstream chat spec.
                vec![text_block(text.clone())]
            }
        }
        Some(Value::Array(items)) => {
            let mut blocks: Vec<SessionChatBlock> = Vec::new();
            for item in items {
                if let Value::String(text) = item {
                    if !text.trim().is_empty() {
                        blocks.push(text_block(text.clone()));
                    }
                    continue;
                }
                let Some(record) = item.as_object() else {
                    continue;
                };
                if let Some(block) = claude_content_block(record) {
                    blocks.push(block);
                }
            }
            blocks
        }
        _ => Vec::new(),
    }
}

fn claude_content_is_reasoning_only(content: Option<&Value>) -> bool {
    let Some(Value::Array(items)) = content else {
        return false;
    };
    !items.is_empty()
        && items.iter().all(|item| {
            item.as_object().is_some_and(|record| {
                record.get("type").and_then(Value::as_str) == Some("thinking")
                    && !claude_thinking_is_narration(record)
            })
        })
}

/// CDXC:SessionChat 2026-09-26 WHY:
/// Claude Code (2.1.281 with Opus 5.5) saves the prose it writes between tool calls as a `thinking` block whose signature the API tags `narration`, and its terminal paints that block as an ordinary reply. Decoded as reasoning, the row never retired the reply chat had already streamed off the terminal (`terminal_stream_retired` in gx-chat-core matches assistant and system rows only), so the same paragraph showed twice: a collapsed thinking row and a reply. The tag is read the way Claude Code's own classifier reads it (signature envelope field 2, then 1, then 8), and a narration block without text stays ordinary thinking, as Claude Code documents.
fn claude_thinking_is_narration(record: &Map<String, Value>) -> bool {
    if extract_string(record.get("thinking")).is_none() {
        return false;
    }
    let Some(signature) = record.get("signature").and_then(Value::as_str) else {
        return false;
    };
    let Ok(envelope) = BASE64_STANDARD.decode(signature) else {
        return false;
    };
    protobuf_bytes_field(&envelope, 2)
        .and_then(|inner| protobuf_bytes_field(inner, 1))
        .and_then(|inner| protobuf_bytes_field(inner, 8))
        == Some(b"narration".as_slice())
}

/// The last length-delimited value of `field` in a protobuf message; `None` when the field is
/// absent or the message does not parse.
fn protobuf_bytes_field(message: &[u8], field: u64) -> Option<&[u8]> {
    let mut found = None;
    let mut rest = message;
    while !rest.is_empty() {
        let key;
        (key, rest) = protobuf_varint(rest)?;
        match key & 7 {
            0 => (_, rest) = protobuf_varint(rest)?,
            1 => rest = rest.get(8..)?,
            2 => {
                let length;
                (length, rest) = protobuf_varint(rest)?;
                let length = usize::try_from(length)
                    .ok()
                    .filter(|length| *length <= rest.len())?;
                let (value, tail) = rest.split_at(length);
                if key >> 3 == field {
                    found = Some(value);
                }
                rest = tail;
            }
            5 => rest = rest.get(4..)?,
            _ => return None,
        }
    }
    found
}

fn protobuf_varint(bytes: &[u8]) -> Option<(u64, &[u8])> {
    let mut value = 0u64;
    for (index, byte) in bytes.iter().enumerate().take(10) {
        value |= u64::from(byte & 0x7f) << (7 * index);
        if byte & 0x80 == 0 {
            return Some((value, &bytes[index + 1..]));
        }
    }
    None
}

/*
CDXC:SessionChat 2026-08-01:
`input_text`/`output_text`/`summary_text` are the Responses-API spellings Codex
writes inside `response_item` content arrays and inside `custom_tool_call_output`
payloads. They carry the same `text` field as Anthropic's `text` block, so the
shared mapper accepts all of them; without this a whole Codex lane decoded to
nothing. `encrypted_content` is deliberately unmapped — it has no readable text.
*/
pub(crate) fn claude_content_block(record: &Map<String, Value>) -> Option<SessionChatBlock> {
    match record.get("type").and_then(Value::as_str) {
        Some("text" | "input_text" | "output_text" | "summary_text") => {
            extract_string(record.get("text")).map(text_block)
        }
        Some("thinking") => {
            // Reasoning surfaces as a text block; the message role marks it as reasoning.
            extract_string(record.get("thinking"))
                .or_else(|| extract_string(record.get("text")))
                .map(text_block)
        }
        Some("tool_use") => Some(SessionChatBlock::ToolCall {
            name: extract_string(record.get("name")).unwrap_or_else(|| "tool".to_string()),
            input: record.get("input").cloned().unwrap_or(Value::Null),
            call_id: extract_string(record.get("id")),
        }),
        Some("tool_result") => Some(SessionChatBlock::ToolResult {
            output: tool_result_output(record.get("content")),
            is_error: if record.get("is_error") == Some(&Value::Bool(true)) {
                Some(true)
            } else {
                None
            },
            call_id: extract_string(record.get("tool_use_id")),
            patch: None,
        }),
        Some("image" | "input_image") => image_ref_block(record),
        _ => None,
    }
}

/// Puts the pictures each tool result returned (`tool_result_pictures`) right after its result.
/// Claude's `Read` of a picture file (`toolUseResult.type` "image") is left out: its call's row
/// already shows that file (`read_images.rs` in gx-chat-core).
fn attach_claude_tool_pictures(
    record: &Map<String, Value>,
    content: Option<&Value>,
    blocks: &mut Vec<SessionChatBlock>,
    pictures_mode: DecodePictures,
) {
    let read_a_picture_file = record
        .get("toolUseResult")
        .and_then(|result| result.get("type"))
        .and_then(Value::as_str)
        == Some("image");
    let Some(Value::Array(items)) = content else {
        return;
    };
    if read_a_picture_file {
        return;
    }
    for item in items.iter().filter_map(Value::as_object) {
        if item.get("type").and_then(Value::as_str) != Some("tool_result") {
            continue;
        }
        let mut pictures = tool_result_pictures(item.get("content"), pictures_mode);
        pictures.extend(crate::session_chat_sounds::tool_result_sounds(
            item.get("content"),
            crate::session_chat_sounds::SoundsOf::AnyTool,
            parse_timestamp(record.get("timestamp")),
        ));
        if pictures.is_empty() {
            continue;
        }
        let id = extract_string(item.get("tool_use_id"));
        let at = blocks.iter().position(
            |block| matches!(block, SessionChatBlock::ToolResult { call_id, .. } if *call_id == id),
        );
        if let Some(at) = at {
            blocks.splice(at + 1..at + 1, pictures);
        }
    }
}

/// Shows a picture pasted straight into Claude Code the way a picture pasted in Ghostex shows:
/// its base64 block is kept once as a file (`pasted_picture_path`) and its bare `[Image #N]` marker
/// becomes `[Image #N](path)`, the reference a Ghostex paste puts in the prompt, in place of the
/// nameless "Pasted image" chip. A picture with no marker left gets one after the words; one that
/// cannot be kept stays the chip.
///
/// CDXC:ChatImport 2026-12-03 DECISION:
/// User (Q6015 A "everywhere"): "we alreayd show the image or pasted screenshot in the chat
/// transcript as a small thumbnail ... i like how things are now, so dont want to change them if
/// possible". A picture pasted in Ghostex reaches Claude as a saved file named in the prompt, and
/// already shows as that thumbnail; one pasted into Claude Code outside Ghostex, which imported
/// chats are mostly made of, was the chip. Writing it as the same reference draws it with the same
/// code on every client, so it looks and opens exactly like a Ghostex paste. Only user rows change,
/// after `claude_content_blocks`, so queue and successor matching read the transcript as before;
/// the bytes stay on this machine and only the path rides the chat's frames.
fn keep_claude_pasted_pictures(
    content: Option<&Value>,
    blocks: &mut Vec<SessionChatBlock>,
    pictures: DecodePictures,
) {
    let resolve = match pictures {
        DecodePictures::Save => crate::session_chat_files::pasted_picture_path,
        DecodePictures::ExistingOnly => crate::session_chat_files::existing_pasted_picture_path,
        DecodePictures::Skip => return,
    };
    let Some(Value::Array(items)) = content else {
        return;
    };
    let is_chip = |block: &SessionChatBlock| {
        matches!(
            block,
            SessionChatBlock::ImageRef {
                path: None,
                url: None,
                ..
            }
        )
    };
    // Each chip's kept file, in the order the chips were decoded.
    let mut kept = items
        .iter()
        .filter_map(Value::as_object)
        .filter(|record| {
            matches!(
                record.get("type").and_then(Value::as_str),
                Some("image" | "input_image")
            ) && image_ref_block(record).as_ref().is_some_and(is_chip)
        })
        .map(|record| {
            inline_picture_data(record)
                .and_then(resolve)
                .map(|path| path.to_string_lossy().into_owned())
        })
        .collect::<std::collections::VecDeque<_>>();
    if kept.iter().all(Option::is_none) {
        return;
    }
    let mut paths = std::collections::VecDeque::new();
    blocks.retain(|block| {
        if !is_chip(block) {
            return true;
        }
        let resolved = kept.pop_front().flatten();
        let keep_chip = resolved.is_none();
        // Keep `None` slots aligned with the original chip order so an unsaved earlier image
        // never causes a later saved image's path to attach to the earlier `[Image #N]` marker.
        paths.push_back(resolved);
        keep_chip
    });
    let mut highest = 0;
    for block in blocks.iter_mut() {
        let SessionChatBlock::Text { text } = block else {
            continue;
        };
        let mut filled = String::with_capacity(text.len());
        let mut rest = text.as_str();
        while let Some((_, end)) =
            crate::session_chat_send::claude_queue_pull::next_bare_image_marker(rest)
        {
            let Some(slot) = paths.pop_front() else {
                break;
            };
            filled.push_str(&rest[..end]);
            if let Some(path) = slot {
                filled.push_str(&format!("({path})"));
            }
            rest = &rest[end..];
        }
        filled.push_str(rest);
        highest = highest.max(highest_image_number(&filled));
        *text = filled;
    }
    let remaining: Vec<String> = paths.into_iter().flatten().collect();
    if remaining.is_empty() {
        return;
    }
    let extra = remaining
        .into_iter()
        .enumerate()
        .map(|(index, path)| format!("[Image #{}]({path})", highest + 1 + index))
        .collect::<Vec<_>>()
        .join(" ");
    match blocks.iter_mut().rev().find_map(|block| match block {
        SessionChatBlock::Text { text } => Some(text),
        _ => None,
    }) {
        Some(text) => {
            text.push(' ');
            text.push_str(&extra);
        }
        None => blocks.push(text_block(extra)),
    }
}

/// The highest `N` among the `[Image #N` markers in `text`.
fn highest_image_number(text: &str) -> usize {
    text.match_indices("[Image #")
        .filter_map(|(at, open)| {
            let digits = &text[at + open.len()..];
            let end = digits
                .bytes()
                .position(|byte| !byte.is_ascii_digit())
                .unwrap_or(digits.len());
            digits[..end].parse::<usize>().ok()
        })
        .max()
        .unwrap_or(0)
}

/// Hands an edit result the patch Claude recorded beside it (`toolUseResult`), so the chat's file
/// change card can show the file's own line numbers and surrounding lines. The record holds one
/// `toolUseResult`, so it is attached only when the row answers a single call.
fn attach_claude_tool_patch(record: &Map<String, Value>, blocks: &mut [SessionChatBlock]) {
    let Some(found) = record
        .get("toolUseResult")
        .and_then(crate::session_chat_file_patch::claude_tool_patch)
    else {
        return;
    };
    let mut results = blocks
        .iter_mut()
        .filter(|block| matches!(block, SessionChatBlock::ToolResult { .. }));
    if let (Some(SessionChatBlock::ToolResult { patch, .. }), None) =
        (results.next(), results.next())
    {
        *patch = Some(found);
    }
}

/*
CDXC:AgentScreenDetection 2026-08-28:
Claude Code records a safeguards refusal as a SYNTHETIC assistant row it writes
itself (`message.model` is `<synthetic>`): `isApiErrorMessage: true` plus
`message.stop_reason == "refusal"` (mirrored in `stop_details.type`), with the
full user-facing explanation — including the category tag and request id — as
the row's only text block. Detection reads exactly those structured fields,
never the prose, so an agent that merely QUOTES an "API Error:" line cannot
trigger it. Transient API errors (retries, overloads) carry
`isApiErrorMessage` without a `refusal` stop reason and are deliberately not
matched: they resolve on their own and a notice for them would be noise.
*/
#[allow(dead_code)]
pub(crate) fn claude_api_refusal_text(line: &str) -> Option<String> {
    claude_api_refusal_record(&parse_json_object(line)?)
}

/// Same as [`claude_api_refusal_text`] for a record the caller already parsed.
pub(crate) fn claude_api_refusal_record(record: &Map<String, Value>) -> Option<String> {
    if record.get("type").and_then(Value::as_str) != Some("assistant")
        || record.get("isApiErrorMessage") != Some(&Value::Bool(true))
    {
        return None;
    }
    let message = record.get("message")?.as_object()?;
    let refusal = message.get("stop_reason").and_then(Value::as_str) == Some("refusal")
        || message
            .get("stop_details")
            .and_then(Value::as_object)
            .and_then(|details| details.get("type"))
            .and_then(Value::as_str)
            == Some("refusal");
    if !refusal {
        return None;
    }
    let text = message
        .get("content")?
        .as_array()?
        .iter()
        .filter_map(|block| {
            let block = block.as_object()?;
            if block.get("type").and_then(Value::as_str) != Some("text") {
                return None;
            }
            block.get("text").and_then(Value::as_str)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// Claude stamps `uuid`/`parentUuid` on every non-sidechain row, including the
/// `system` and `attachment` rows a prompt can hang off, so the whole tree is
/// readable from the same scan the decoder already runs.
pub(crate) fn claude_transcript_lineage(
    line: &str,
    fallback_id: &str,
) -> Option<TranscriptLineage> {
    claude_transcript_lineage_record(&parse_json_object(line)?, fallback_id)
}

/// Same rule as `claude_transcript_lineage` for a record the caller already
/// parsed. The branch scanner reads several fields per row and must not pay for
/// a second parse of every line.
pub(crate) fn claude_transcript_lineage_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<TranscriptLineage> {
    if record.get("isSidechain") == Some(&Value::Bool(true)) {
        return None;
    }
    let record_type = record.get("type").and_then(Value::as_str);
    if record_type == Some(CLAUDE_QUEUE_RECORD_TYPE) {
        return Some(TranscriptLineage {
            id: fallback_id.to_string(),
            parent_id: None,
            queue: Some(claude_queue_operation(record)?),
            delivered_queue_keys: Vec::new(),
            leaf_marker: None,
            answer: false,
            start_hook: false,
        });
    }
    if record_type == Some(CLAUDE_LEAF_MARKER_RECORD_TYPE) {
        if record.get("explicit") != Some(&Value::Bool(true)) {
            return None;
        }
        let leaf_marker = match extract_string(record.get("leafUuid")) {
            Some(leaf) if leaf == CLAUDE_REWIND_SETTLED_LEAF_SENTINEL => return None,
            Some(leaf) => TranscriptLeafMarker::Row(leaf),
            None => TranscriptLeafMarker::Empty,
        };
        return Some(TranscriptLineage {
            id: fallback_id.to_string(),
            parent_id: None,
            queue: None,
            delivered_queue_keys: Vec::new(),
            leaf_marker: Some(leaf_marker),
            answer: false,
            start_hook: false,
        });
    }
    Some(TranscriptLineage {
        id: extract_string(record.get("uuid"))?,
        parent_id: extract_string(record.get("parentUuid"))
            .or_else(|| claude_compaction_parent(record)),
        queue: None,
        delivered_queue_keys: claude_delivered_queue_keys(record),
        leaf_marker: None,
        answer: record_type == Some("assistant"),
        start_hook: record
            .get("attachment")
            .and_then(|attachment| attachment.get("hookEvent"))
            .and_then(Value::as_str)
            == Some("SessionStart"),
    })
}

/// CDXC:SessionChat 2026-11-12 WHY:
/// Claude writes a compaction as a `compact_boundary` row with no `parentUuid` and the last row before it as `logicalParentUuid`, and a Claude process that compacted keeps the earlier prompts in its /rewind list. With the boundary parentless, a rewind to one of those prompts was refused as "not a prompt of this conversation", which the chat takes as a message the agent never took, so Rewind closed and did nothing; and once rewound, the rows after the boundary did not descend from the retracted prompt, so the chat would have kept showing them. The boundary hangs off its logical parent instead. Which compactions the rewind may cross is decided in session_chat_rewind.rs (`active_conversation`).
fn claude_compaction_parent(record: &Map<String, Value>) -> Option<String> {
    (record.get("type").and_then(Value::as_str) == Some("system")
        && record.get("subtype").and_then(Value::as_str) == Some("compact_boundary"))
    .then(|| extract_string(record.get("logicalParentUuid")))
    .flatten()
}

/*
CDXC:SessionChat 2026-11-07 WHY:
The branch scan reads every row above a history page for its lineage alone, and
parsed each one into a whole `Value` to do it, tool payloads included: most of
the CPU of re-reading the coordinator's 890 MB transcript (backlog-1107). Only
the top-level fields below are read by `claude_transcript_lineage_record` and
`claude_record_type_can_be_prompt`, and only a `user` row also needs its
`message`, so every other row keeps just these fields and skips the rest
without building it. A `user` row, a line that is not an object, a repeated
key and a line that does not parse all take the full parse, so the result is
the same map, field for field, that `parse_json_object` gives.
*/
#[derive(serde::Deserialize)]
struct ClaudeLineageFields {
    #[serde(rename = "type", default, deserialize_with = "present")]
    record_type: Option<Value>,
    #[serde(rename = "isSidechain", default, deserialize_with = "present")]
    is_sidechain: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    explicit: Option<Value>,
    #[serde(rename = "leafUuid", default, deserialize_with = "present")]
    leaf_uuid: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    uuid: Option<Value>,
    #[serde(rename = "parentUuid", default, deserialize_with = "present")]
    parent_uuid: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    content: Option<Value>,
    #[serde(rename = "isMeta", default, deserialize_with = "present")]
    is_meta: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    operation: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    text: Option<Value>,
    #[serde(rename = "promptSource", default, deserialize_with = "present")]
    prompt_source: Option<Value>,
    #[serde(rename = "queueSkipAttachments", default, deserialize_with = "present")]
    queue_skip_attachments: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    subtype: Option<Value>,
    #[serde(rename = "logicalParentUuid", default, deserialize_with = "present")]
    logical_parent_uuid: Option<Value>,
    #[serde(default)]
    attachment: Option<ClaudeHookFields>,
}

#[derive(serde::Deserialize)]
struct ClaudeHookFields {
    #[serde(rename = "hookEvent", default)]
    hook_event: Option<Value>,
}

/// A field that is there, `null` included (a plain `Option` would read `null` as missing).
fn present<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    serde::Deserialize::deserialize(deserializer).map(Some)
}

/// The fields of a transcript line that its lineage and prompt check read; `None` when the line
/// is not a JSON object.
pub(crate) fn claude_lineage_fields(line: &str) -> Option<Map<String, Value>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return parse_json_object(line);
    }
    let Ok(fields) = serde_json::from_str::<ClaudeLineageFields>(trimmed) else {
        return parse_json_object(line);
    };
    if fields.record_type.as_ref().and_then(Value::as_str) == Some("user") {
        return parse_json_object(line);
    }
    let mut record = Map::new();
    for (key, value) in [
        ("type", fields.record_type),
        ("isSidechain", fields.is_sidechain),
        ("explicit", fields.explicit),
        ("leafUuid", fields.leaf_uuid),
        ("uuid", fields.uuid),
        ("parentUuid", fields.parent_uuid),
        ("content", fields.content),
        ("isMeta", fields.is_meta),
        ("operation", fields.operation),
        ("text", fields.text),
        ("promptSource", fields.prompt_source),
        ("queueSkipAttachments", fields.queue_skip_attachments),
        ("subtype", fields.subtype),
        ("logicalParentUuid", fields.logical_parent_uuid),
    ] {
        if let Some(value) = value {
            record.insert(key.to_string(), value);
        }
    }
    if let Some(event) = fields.attachment.and_then(|hook| hook.hook_event) {
        record.insert(
            "attachment".to_string(),
            serde_json::json!({ "hookEvent": event }),
        );
    }
    Some(record)
}

/// A Claude row can only decode to a `User` message when it is one of these
/// types, so the branch scanner skips the decode for every other row instead of
/// paying for one on assistant rows that carry whole tool payloads.
pub(crate) fn claude_record_type_can_be_prompt(record: &Map<String, Value>) -> bool {
    matches!(
        record.get("type").and_then(Value::as_str),
        Some("user" | CLAUDE_ATTACHMENT_RECORD_TYPE)
    )
}

/*
CDXC:SessionChat 2026-08-19:
Queue text is matched between the enqueue row and the removal row that releases
it, and the two are not byte-identical (the removal echoes what the composer
finally submitted). Whitespace folding is the narrowest normalization that
makes them agree.
*/
fn queued_prompt_key(text: &str) -> String {
    let text = strip_claude_pasted_content_envelopes(text);
    cross_session_queue_key(&text)
        .unwrap_or(text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// CDXC:SessionChat 2026-09-25 WHY:
/// Claude writes a peer message's `hop-chain` attribute on its enqueue row only; the removal row and the delivered row drop it. Keyed by its opening tag, the queued copy never matched its release and stayed on screen next to the delivered message, so a `<cross-session-message>` envelope is keyed by its body.
fn cross_session_queue_key(text: &str) -> Option<String> {
    CLAUDE_AGENT_ENVELOPES.iter().find_map(|(open, close)| {
        let rest = text.trim().strip_prefix(open)?;
        if !rest.starts_with([' ', '>']) {
            return None;
        }
        let body = rest.split_once('>')?.1.strip_suffix(close)?;
        Some(format!("{open}>{body}"))
    })
}

/// CDXC:SessionChat 2026-09-08 DECISION:
/// User: agent finished/stopped notifications should not appear twice in a row.
/// CDXC:SessionChat 2026-09-08 WHY:
/// Claude can dequeue a newer agent notification ahead of older background-command notifications, so treating its content-free `dequeue` as FIFO removes the wrong entry and leaves a duplicate queued pill.
/// The delivered `user` row names the actual content; `queued_command` attachments already have a keyed `remove` and must not release a second identical entry.
/// Match each delivery, not task ids globally, because a resumed agent can finish more than once.
fn claude_delivered_queue_keys(record: &Map<String, Value>) -> Vec<String> {
    if is_repeated_row(record) {
        return Vec::new();
    }
    if let Some(command) = claude_bash_input_command(record) {
        return vec![queued_prompt_key(&command)];
    }
    if record.get("type").and_then(Value::as_str) != Some("user")
        || (record.get("promptSource").and_then(Value::as_str) != Some("queued")
            && record.get("queueSkipAttachments") != Some(&Value::Bool(true)))
    {
        return Vec::new();
    }
    let content = as_record(record.get("message")).and_then(|message| message.get("content"));
    let blocks = claude_content_blocks(content);
    // A peer message was queued as its bare envelope; the delivered row wraps it in Claude's preamble.
    if record.get("isMeta") == Some(&Value::Bool(true)) {
        if let Some(envelope) = claude_cross_session_envelope(&blocks) {
            return vec![queued_prompt_key(&envelope)];
        }
    }
    blocks
        .into_iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => {
                let key = queued_prompt_key(&text);
                (!key.is_empty()).then_some(key)
            }
            _ => None,
        })
        .collect()
}

/// CDXC:SessionChat 2026-10-07 WHY:
/// A `!` line sent while Claude is busy waits in its queue as `enqueue` with the command without its `!`, and is released by a content-free `dequeue` and delivered as a plain `<bash-input>cmd</bash-input>` row with no `promptSource`, so the queued row matched no release and stayed on screen as a "queued" bubble after the command had run. The `<bash-input>` row names the command, which is the queue entry's key.
fn claude_bash_input_command(record: &Map<String, Value>) -> Option<String> {
    if record.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    let content = as_record(record.get("message")).and_then(|message| message.get("content"));
    let text = claude_content_blocks(content)
        .into_iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text),
            _ => None,
        })
        .collect::<String>();
    let command = text
        .trim()
        .strip_prefix("<bash-input>")?
        .strip_suffix("</bash-input>")?;
    let command = command
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let command = command.trim();
    (!command.is_empty()).then(|| command.to_string())
}

/// CDXC:SessionChat 2026-11-23 WHY:
/// Claude Code's experimental Code Mode (`CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1`) enqueues settled
/// async `REPL` eval results (`<event kind="repl-eval" ...>`) and pending status lines
/// (`<event kind="repl-status" ...>`) as `queue-operation` `enqueue` rows, then drains them with a
/// content-free `dequeue` into the `Poll` `tool_result` (which carries cryptographic nonces and
/// decodes as a `Tool` row, not a `promptSource: "queued"` user row). Decoding those `enqueue`
/// rows left every eval permanently pinned as a `role: "user", queued: true` bubble duplicating
/// `Poll`'s tool result and leaked `outstanding_queued_prompts`. Skipping them here and in
/// `decode_claude_queued_prompt` fixes desktop, web, `ghostex read-session-chat`, queue checks,
/// and already-installed phone apps together.
/// SEE-ALSO: packages/gx-chat-core/src/transcript/noise.rs (`parse_claude_repl_event`).
fn claude_queue_operation(record: &Map<String, Value>) -> Option<TranscriptQueueOp> {
    let raw_content = extract_string(record.get("content"));
    if raw_content
        .as_deref()
        .is_some_and(is_claude_repl_event_text)
    {
        return None;
    }
    let key = raw_content
        .map(|content| queued_prompt_key(&content))
        .filter(|key| !key.is_empty());
    match record.get("operation").and_then(Value::as_str)? {
        "enqueue" => Some(TranscriptQueueOp::Enqueued {
            key: key.unwrap_or_default(),
        }),
        "remove" => Some(TranscriptQueueOp::Left { key }),
        "popAll" => Some(TranscriptQueueOp::Cleared),
        _ => None,
    }
}

const CLAUDE_INTERRUPT_MARKER_PREFIX: &str = "[Request interrupted by user";

/// CDXC:SessionChat 2026-10-28 WHY: Claude Code 2.1.311 ends a turn whose tool call the user
/// refused (Deny, or the permission card's No) with a plain user row, "[Request interrupted by
/// user for tool use]", that carries no `interruptedMessageId` and is followed by no assistant
/// row and no Stop hook. Only rows with that field counted as an interrupt, so the turn stayed
/// "working" in every client until the next prompt (found testing on Linux; gxserver, every
/// platform). Claude's own marker text ends the turn too.
fn claude_interrupt_marker_row(record: &Map<String, Value>) -> bool {
    if record.get("type").and_then(Value::as_str) != Some("user")
        || record.get("isMeta").and_then(Value::as_bool) == Some(true)
    {
        return false;
    }
    let Some(content) = record
        .get("message")
        .and_then(Value::as_object)
        .and_then(|message| message.get("content"))
    else {
        return false;
    };
    let text = match content {
        Value::String(text) => Some(text.as_str()),
        Value::Array(blocks) => match blocks.as_slice() {
            [only] if only.get("type").and_then(Value::as_str) == Some("text") => {
                only.get("text").and_then(Value::as_str)
            }
            _ => None,
        },
        _ => None,
    };
    text.is_some_and(|text| {
        text.trim_start()
            .starts_with(CLAUDE_INTERRUPT_MARKER_PREFIX)
    })
}

fn claude_interrupted_message_id(record: &Map<String, Value>) -> Option<String> {
    if record.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    extract_string(record.get("interruptedMessageId"))
}

const CLAUDE_QUEUE_RECORD_TYPE: &str = "queue-operation";
const CLAUDE_LEAF_MARKER_RECORD_TYPE: &str = "last-prompt";
/// CDXC:SessionChat 2026-10-09 WHY: After Escape rewinds an unanswered prompt, Claude Code writes an explicit `last-prompt` naming the nil UUID right AFTER the next turn's first rows (its `rowsQueued` bookkeeping): it names no row and rewinds nothing, and the turn carries on from those rows. Read as a leaf marker it was a rewind to a row that never exists: the live follower answered it with a fresh snapshot while it was still the newest line, the cutoff dropped every older row, and the chat showed only the new turn from then on (twice on 2026-10-09). So it is bookkeeping, like a non-explicit row.
const CLAUDE_REWIND_SETTLED_LEAF_SENTINEL: &str = "00000000-0000-0000-0000-000000000000";
const CLAUDE_ATTACHMENT_RECORD_TYPE: &str = "attachment";
const CLAUDE_QUEUED_COMMAND_ATTACHMENT: &str = "queued_command";

/*
CDXC:SessionChat 2026-08-19:
A prompt the user typed mid-turn is NOT written as a `user` row when the
harness injects it into the running turn: the queue entry is released as an
`attachment`/`queued_command` row and the model answers from that. The prompt
therefore exists nowhere else in the file (verified on `13b6c3ae…`, where "please
babysit this pr …" appears only as the enqueue row, its removal row, and this
attachment), so skipping it dropped a real, answered user turn from chat while
the terminal showed it — and the optimistic echo that stood in for it vanished
on the next remount.

Every `queued_command` is decoded, not just the human-authored ones: the
harness-injected envelopes it also carries (`<task-notification>`,
`<cross-session-message>`) are exactly what the shared noise classifier already
collapses for ordinary user rows, so routing them through the same rule keeps
one source of truth instead of an `origin.kind` whitelist that silently drops
turns whenever the harness adds a kind.
*/
/// Extract the prompt text from a Claude `queued_command` attachment. Terminal mode stores
/// `attachment.prompt` as a plain JSON string, while Native (`stream-json` input) stores it as an
/// array of content blocks (`[{"type":"text","text":"..."}]`).
fn extract_claude_queued_command_prompt(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let mut parts: Vec<&str> = Vec::new();
            for item in items {
                match item {
                    Value::String(text) if !text.is_empty() => parts.push(text),
                    Value::Object(block) => {
                        let kind = block.get("type").and_then(Value::as_str);
                        if matches!(kind, None | Some("text") | Some("input_text")) {
                            if let Some(text) = block.get("text").and_then(Value::as_str) {
                                if !text.is_empty() {
                                    parts.push(text);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        _ => None,
    }
}

fn decode_claude_queued_command(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    let attachment = as_record(record.get("attachment"))?;
    if attachment.get("type").and_then(Value::as_str) != Some(CLAUDE_QUEUED_COMMAND_ATTACHMENT) {
        return None;
    }
    let prompt = strip_claude_pasted_content_envelopes(&extract_claude_queued_command_prompt(
        attachment.get("prompt"),
    )?);
    if prompt.trim().is_empty() {
        return None;
    }
    Some(SessionChatMessage {
        id: extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
        role: SessionChatRole::User,
        blocks: vec![text_block(prompt)],
        timestamp: parse_timestamp(record.get("timestamp"))
            .or_else(|| parse_timestamp(attachment.get("timestamp"))),
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    })
}

/// The enqueue row is the only record of a prompt while it waits in the queue.
/// It is published immediately and retracted by the reader the moment the queue
/// releases it, so the label can never outlive the wait.
fn decode_claude_queued_prompt(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    if record.get("operation").and_then(Value::as_str) != Some("enqueue") {
        return None;
    }
    let content = strip_claude_pasted_content_envelopes(&extract_string(record.get("content"))?);
    if content.trim().is_empty() || is_claude_repl_event_text(&content) {
        return None;
    }
    Some(SessionChatMessage {
        id: fallback_id.to_string(),
        role: SessionChatRole::User,
        blocks: vec![text_block(content)],
        timestamp: parse_timestamp(record.get("timestamp")),
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: true,
        api_error: None,
        custom_message: None,
        compaction: None,
    })
}

/// The envelopes Claude delivers another agent's message in: a peer session's, and one of the session's own background agents'.
const CLAUDE_AGENT_ENVELOPES: [(&str, &str); 2] = [
    ("<cross-session-message", "</cross-session-message>"),
    ("<agent-message", "</agent-message>"),
];

/// CDXC:SessionChat 2026-09-25 WHY:
/// A message another Claude session sent renders as chat's message-from-another-agent card. When it reaches an idle session Claude writes a meta user row: a one-line preamble ("Another Claude session sent a message:"), the `<cross-session-message>` envelope, then trust instructions meant for the model. The meta filter dropped the whole row, so chat never showed the message. Only the envelope is kept, the same text a mid-turn delivery's `queued_command` carries, so both deliveries render alike. Anything longer than one line before the envelope (a compaction summary quoting one) is not a delivery.
/// A background agent's `<agent-message>` arrives the same way and is kept the same way (2026-09-30).
/// SEE-ALSO: packages/gx-chat-core/src/transcript/agent_message.rs parses the envelope into the card.
/// Claude's scheduled wake-up (a `/loop` ScheduleWakeup or a CronCreate job firing) as the harness row the chat folds: `<scheduled-wakeup>` around the prompt the timer runs.
///
/// CDXC:SessionChat 2026-10-20 WHY:
/// Claude writes a fired timer as a `scheduled_task_fire` system row and an `isMeta` user row (`turnOrigin: "scheduled"`) holding its prompt. Both were dropped, so nothing in the chat marked the wake-up: the reply the agent then wrote landed in the same turn as the reply before the timer, which folded that earlier reply (often the long report the reader wanted) away as work, in gxserver's collapsed history and in the chat core alike. Kept as a harness user row, it ends the earlier turn the way a task notification does (`wakes_settled_agent` in gx-chat-core's `turns.rs`).
/// SEE-ALSO: packages/gx-chat-core/src/transcript/noise.rs (`collapsed_tag_label`)
fn claude_scheduled_wakeup(
    record: &Map<String, Value>,
    blocks: &[SessionChatBlock],
) -> Option<String> {
    if record.get("turnOrigin").and_then(Value::as_str) != Some("scheduled")
        && record.get("scheduledTaskId").is_none()
    {
        return None;
    }
    let prompt = blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    Some(format!(
        "<scheduled-wakeup>{}</scheduled-wakeup>",
        prompt.trim()
    ))
}

fn claude_cross_session_envelope(blocks: &[SessionChatBlock]) -> Option<String> {
    let text = blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("");
    let (start, open, close) = CLAUDE_AGENT_ENVELOPES
        .iter()
        .filter_map(|(open, close)| Some((text.find(open)?, *open, *close)))
        .min_by_key(|(start, _, _)| *start)?;
    if text[..start].trim().contains('\n') || !text[start + open.len()..].starts_with([' ', '>']) {
        return None;
    }
    let end = text.rfind(close)? + close.len();
    (end > start).then(|| text[start..end].to_string())
}

/// CDXC:SessionChat 2026-10-17 WHY:
/// When Claude Code resumes a thread whose last row is a user or attachment row nothing answered (a `/rename` leaves a meta reminder row, an injected notice), it writes a `<synthetic>` assistant row "No response requested." to keep its message alternation; its own UI treats the row as empty. Decoded as a reply, it landed hours after the previous turn's report, became that turn's final reply, folded the real report into "Worked" and stretched the time to the resume ("Worked 413m 24s"). The `<synthetic>` model and missing `isApiErrorMessage` are what mark it; a model that writes the same words itself keeps its reply.
fn is_claude_no_response_placeholder(record: &Map<String, Value>) -> bool {
    let Some(message) = as_record(record.get("message")) else {
        return false;
    };
    record.get("type").and_then(Value::as_str) == Some("assistant")
        && record.get("isApiErrorMessage") != Some(&Value::Bool(true))
        && message.get("model").and_then(Value::as_str) == Some("<synthetic>")
        && matches!(
            claude_content_blocks(message.get("content")).as_slice(),
            [SessionChatBlock::Text { text }] if text == "No response requested."
        )
}

/// CDXC:SessionChat 2026-11-24 WHY: Claude Code 2.1.33x writes what a slash command printed (`/context`, `/cost`, `/model`…) as a `system` row with subtype `local_command` whose `content` holds `<local-command-stdout>…`, where older versions wrote a `user` row. The decoder kept only informational system rows, so `/context` sent from the chat showed the user's bubble and nothing else, in Native and terminal Claude chats alike (found testing Native Claude on Linux). It is decoded as the user row the older format was, which the chat core already draws as the command's output note (`command_output_note` in packages/gx-chat-core/src/transcript/noise.rs).
fn decode_claude_local_command_output(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    if record.get("type").and_then(Value::as_str) != Some("system")
        || record.get("subtype").and_then(Value::as_str) != Some("local_command")
    {
        return None;
    }
    let content = extract_string(record.get("content"))?;
    let trimmed = content.trim_start();
    if !(trimmed.starts_with("<local-command-stdout")
        || trimmed.starts_with("<local-command-stderr"))
    {
        return None;
    }
    Some(SessionChatMessage {
        id: extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
        role: SessionChatRole::User,
        blocks: vec![text_block(content)],
        timestamp: parse_timestamp(record.get("timestamp")),
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error: None,
        custom_message: None,
        compaction: None,
    })
}

/// What Claude Code's `compact_boundary` row records: `compactMetadata.preTokens`, `postTokens`
/// when present, and whether a `/compact` started it (`trigger`).
fn claude_compaction_info(record: &Map<String, Value>) -> Option<SessionChatCompaction> {
    let metadata = record
        .get("compactMetadata")
        .or_else(|| record.get("compact_metadata"))
        .and_then(Value::as_object)?;
    let tokens_before = metadata
        .get("preTokens")
        .or_else(|| metadata.get("pre_tokens"))
        .and_then(Value::as_u64);
    let tokens_after = metadata
        .get("postTokens")
        .or_else(|| metadata.get("post_tokens"))
        .and_then(Value::as_u64);
    let trigger = metadata
        .get("trigger")
        .and_then(Value::as_str)
        .map(str::to_string);
    let counts = SessionChatCompaction::from_counts(tokens_before, tokens_after);
    if counts.is_none() && trigger.is_none() {
        return None;
    }
    let (tokens_before, tokens_after) =
        counts.map_or((None, None), |info| (info.tokens_before, info.tokens_after));
    Some(SessionChatCompaction {
        tokens_before,
        tokens_after,
        trigger,
    })
}

/// A Claude Code transcript line as a chat row; a continued import's first message shows without
/// its handover lead-in (chat_import/continued.rs). Skips saving inline pictures.
pub fn decode_claude_transcript_line(line: &str, fallback_id: &str) -> Option<SessionChatMessage> {
    decode_claude_line(line, fallback_id, DecodePictures::Skip)
        .map(crate::chat_import::continued::hide_lead_in)
}

/// [`decode_claude_transcript_line`] saving inline tool and pasted pictures to `<data>/i/`
/// (opened chats).
pub fn decode_claude_transcript_line_saving_pictures(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_claude_line(line, fallback_id, DecodePictures::Save)
        .map(crate::chat_import::continued::hide_lead_in)
}

/// [`decode_claude_transcript_line`] resolving only already-saved `<data>/i/` pictures.
pub fn decode_claude_transcript_line_existing_pictures(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_claude_line(line, fallback_id, DecodePictures::ExistingOnly)
        .map(crate::chat_import::continued::hide_lead_in)
}

/// [`decode_claude_transcript_line`] with the lead-in left in, for reading which history a
/// transcript continues (session_chat_fork_stitch.rs).
pub(crate) fn decode_claude_transcript_line_raw(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_claude_line(line, fallback_id, DecodePictures::Skip)
}

/// A Claude Code transcript line as Claude itself shows it: no handover lead-in hidden and a
/// picture pasted straight into Claude Code left as its bare `[Image #N]` marker. For matching rows
/// on Claude's own screens (the rewind picker, session_chat_rewind.rs), which show the prompt as
/// typed.
pub(crate) fn decode_claude_transcript_line_as_typed(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_claude_line(line, fallback_id, DecodePictures::Skip)
}

/// Same as [`decode_claude_transcript_line`] for a record the caller already parsed.
pub(crate) fn decode_claude_transcript_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatMessage> {
    decode_claude_transcript_record_with_pictures(record, fallback_id, DecodePictures::Skip)
}

/// Same as [`decode_claude_transcript_record`] with explicit picture handling.
pub(crate) fn decode_claude_transcript_record_with_pictures(
    record: &Map<String, Value>,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    decode_claude_record(record, fallback_id, pictures)
        .map(crate::chat_import::continued::hide_lead_in)
}

fn decode_claude_line(
    line: &str,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    let record = parse_json_object(line)?;
    decode_claude_record(&record, fallback_id, pictures)
}

fn decode_claude_record(
    record: &Map<String, Value>,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    let mut message = decode_claude_record_as_written(record, fallback_id, pictures)?;
    // Here and not in the chat core, so phones already installed don't show it either.
    for block in &mut message.blocks {
        if let SessionChatBlock::Text { text } = block {
            if let Some(shown) =
                crate::acp::claude_session_start_hook::without_compact_receipt(text)
            {
                *text = shown;
            }
        }
    }
    Some(message)
}

fn decode_claude_record_as_written(
    record: &Map<String, Value>,
    fallback_id: &str,
    pictures: DecodePictures,
) -> Option<SessionChatMessage> {
    // Quick Compact's summary, and the messages it kept: those are further up already.
    if is_summary_row(record) || is_repeated_row(record) {
        return None;
    }
    let role = record.get("type").and_then(Value::as_str)?;
    if role == CLAUDE_ATTACHMENT_RECORD_TYPE {
        return decode_claude_queued_command(record, fallback_id);
    }
    if role == CLAUDE_QUEUE_RECORD_TYPE {
        return decode_claude_queued_prompt(record, fallback_id);
    }
    if let Some(output) = decode_claude_local_command_output(record, fallback_id) {
        return Some(output);
    }
    if role == "system" {
        if let Some(row) = crate::session_chat_claude_model_change::decode_claude_model_change(
            record,
            extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
            parse_timestamp(record.get("timestamp")),
        ) {
            return Some(row);
        }
    }
    if role == "system" && record.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
    {
        return Some(SessionChatMessage {
            id: extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
            role: SessionChatRole::System,
            blocks: vec![text_block(CONTEXT_COMPACTED_STATUS_TEXT)],
            timestamp: parse_timestamp(record.get("timestamp")),
            source: SessionChatSource::Transcript,
            turn_id: None,
            byte_offset: None,
            async_questions: None,
            queued: false,
            api_error: None,
            custom_message: None,
            compaction: claude_compaction_info(record),
        });
    }
    /*
    Claude Code records composer rejections as top-level informational system
    rows, not as assistant content. These are the only durable explanation for
    a prompt that never reached the model (for example `Unknown command` and
    `Args from unknown skill`), and the terminal prints them as ordinary
    visible warning lines. Keep only warning/error informational rows: the
    other system record families are lifecycle/config plumbing the terminal
    does not present as conversation content.
    */
    if role == "system"
        && record.get("subtype").and_then(Value::as_str) == Some("informational")
        && (matches!(
            record.get("level").and_then(Value::as_str),
            Some("warning" | "error")
        ) || claude_idle_compaction_notice(&record))
    {
        let content = extract_string(record.get("content"))?;
        return Some(SessionChatMessage {
            id: extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
            role: SessionChatRole::System,
            blocks: vec![text_block(content)],
            timestamp: parse_timestamp(record.get("timestamp")),
            source: SessionChatSource::Transcript,
            turn_id: None,
            byte_offset: None,
            async_questions: None,
            queued: false,
            api_error: None,
            custom_message: None,
            compaction: None,
        });
    }
    if (role != "user" && role != "assistant") || is_claude_no_response_placeholder(&record) {
        return None;
    }
    let timestamp = parse_timestamp(record.get("timestamp"));
    let record_message_id =
        extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string());

    // (A) Interruption marker — highest precedence.
    if claude_interrupted_message_id(&record).is_some() {
        return Some(SessionChatMessage {
            id: record_message_id,
            role: SessionChatRole::System,
            blocks: vec![text_block(INTERRUPTED_STATUS_TEXT)],
            timestamp,
            source: SessionChatSource::Transcript,
            turn_id: None,
            byte_offset: None,
            async_questions: None,
            queued: false,
            api_error: None,
            custom_message: None,
            compaction: None,
        });
    }

    let message = record.get("message").and_then(Value::as_object);
    let content = message.and_then(|inner| inner.get("content"));
    let mut decoded_blocks = claude_content_blocks(content);
    attach_claude_tool_patch(&record, &mut decoded_blocks);
    attach_claude_tool_pictures(&record, content, &mut decoded_blocks, pictures);
    if role == "user" {
        decoded_blocks = decoded_blocks
            .into_iter()
            .map(unwrap_claude_pasted_content_block)
            .collect();
        keep_claude_pasted_pictures(content, &mut decoded_blocks, pictures);
    }
    if decoded_blocks.is_empty() {
        return None;
    }

    // (B) Injected/meta user turns keep only genuine tool-result output.
    let is_injected_user_turn = role == "user"
        && (record.get("isMeta") == Some(&Value::Bool(true))
            || record.get("isSynthetic") == Some(&Value::Bool(true))
            || record.get("isCompactSummary") == Some(&Value::Bool(true)));
    let cross_session_envelope = (role == "user"
        && record.get("isMeta") == Some(&Value::Bool(true)))
    .then(|| claude_cross_session_envelope(&decoded_blocks))
    .flatten();
    let scheduled_wakeup = (role == "user" && record.get("isMeta") == Some(&Value::Bool(true)))
        .then(|| claude_scheduled_wakeup(&record, &decoded_blocks))
        .flatten();
    let blocks: Vec<SessionChatBlock> = if let Some(envelope) = cross_session_envelope {
        vec![text_block(envelope)]
    } else if let Some(wakeup) = scheduled_wakeup {
        vec![text_block(wakeup)]
    } else if is_injected_user_turn {
        decoded_blocks
            .into_iter()
            .filter(is_tool_result_block)
            .collect()
    } else {
        decoded_blocks
    };
    if blocks.is_empty() {
        return None;
    }

    /*
    CDXC:SessionChat 2026-08-01:
    `uuid` is per-ROW; `message.id` is per-API-RESPONSE and is shared by every
    row Claude writes for one assistant turn. Falling back to `message.id` gave
    several rows the same chat id, and the client assembler's id-dedup then
    dropped all but the first — messages silently missing from chat while the
    terminal showed them. The fallback is the reader-supplied
    `<path>:<zero-padded byte offset>` id instead: unique per line and identical
    from every read path, so re-emitted tails still dedup correctly.
    */
    let message_id = extract_string(record.get("uuid"));
    let final_role = if role == "user" {
        // CDXC:SessionChat 2026-11-28 WHY: issue #791, "screenshots returned by tool calls
        // (tool-result messages with images) are drawn as right-aligned user bubbles with a
        // timestamp, as if I had sent them". `attach_claude_tool_pictures` puts a result's
        // pictures right after it, so a row of results alone no longer held results alone and
        // fell through to the user's role. Those pictures are the tool's output: the row stays a
        // tool row, as Codex's and Pi's rows with pictures already are. A sound is the same.
        let only_tool_results = blocks.iter().any(is_tool_result_block)
            && blocks.iter().all(|block| {
                is_tool_result_block(block)
                    || matches!(
                        block,
                        SessionChatBlock::ImageRef { .. } | SessionChatBlock::SoundRef { .. }
                    )
            });
        if only_tool_results {
            SessionChatRole::Tool
        } else {
            SessionChatRole::User
        }
    } else if claude_content_is_reasoning_only(content) {
        SessionChatRole::Reasoning
    } else {
        SessionChatRole::Assistant
    };
    // Claude's own record of a failed call (a `<synthetic>` row): the chat draws the transient ones and a reply a safety check stopped, which Claude records as an invalid request, as an error card (packages/gx-chat-core/src/transcript/api_errors.rs).
    let api_error = (final_role == SessionChatRole::Assistant
        && record.get("isApiErrorMessage") == Some(&Value::Bool(true)))
    .then(|| {
        if claude_api_refusal_record(&record).is_some() {
            return ghostex_gx_chat_core::transcript::api_errors::REFUSAL_API_ERROR_CODE
                .to_string();
        }
        extract_string(record.get("error")).unwrap_or_else(|| "unknown".to_string())
    });
    Some(SessionChatMessage {
        id: message_id.unwrap_or_else(|| fallback_id.to_string()),
        role: final_role,
        blocks,
        timestamp,
        source: SessionChatSource::Transcript,
        turn_id: None,
        byte_offset: None,
        async_questions: None,
        queued: false,
        api_error,
        custom_message: None,
        compaction: None,
    })
}

// ---------------------------------------------------------------------------
// Codex decoder (upstream chat spec §2.3)
// ---------------------------------------------------------------------------

pub(crate) const KNOWN_HARNESS_TAG_NAMES: &[&str] = &[
    "agent-message",
    "bash-input",
    "bash-stderr",
    "bash-stdout",
    "command-args",
    "command-message",
    "command-name",
    "cross-session-message",
    "fork-boilerplate",
    "local-command-caveat",
    "local-command-stderr",
    "local-command-stdout",
    "mcp-polling-update",
    "mcp-resource-update",
    "scheduled-wakeup",
    "system-reminder",
    "task-notification",
    "teammate-message",
    "user-memory-input",
    "user-prompt-submit-hook",
];

const AUTHENTIC_EVENT_NONCES_PREFIX: &str = "<system>authentic event nonces for this delivery:";

const HARNESS_INJECTED_TURN_PREFIXES: &[&str] = &[
    "<channel source=",
    AUTHENTIC_EVENT_NONCES_PREFIX,
    "[request interrupted",
    "a message arrived from ",
    "another claude session sent a message",
    "no response requested.",
    "caveat: the messages below were generated by the user while running local commands",
    "this session is being continued from a previous conversation",
];

/// Matches Claude Code's Code Mode internal REPL poll events (`<event kind="repl-eval" ...>` and
/// `<event kind="repl-status" ...>`), with or without a leading nonce attribute or the
/// `<system>authentic event nonces for this delivery:` header. A bare `<event>` without a Code
/// Mode `kind` attribute returns `None` so user-pasted XML stays prose.
pub(crate) fn claude_repl_event_kind(text: &str) -> Option<&'static str> {
    let mut rest = text.trim_start();
    if rest
        .as_bytes()
        .get(..AUTHENTIC_EVENT_NONCES_PREFIX.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(AUTHENTIC_EVENT_NONCES_PREFIX.as_bytes()))
    {
        let close_system = rest.find("</system>")?;
        rest = rest[close_system + "</system>".len()..].trim_start();
    }
    let after_open = rest
        .as_bytes()
        .get(..6)
        .filter(|head| head.eq_ignore_ascii_case(b"<event"))
        .map(|_| &rest[6..])?;
    if !after_open.starts_with(|ch: char| ch.is_ascii_whitespace()) {
        return None;
    }
    let close = after_open
        .as_bytes()
        .iter()
        .take(1024)
        .position(|&byte| byte == b'>')?;
    let attrs = &after_open[..close];
    for kind in ["repl-eval", "repl-status"] {
        if has_xml_attr_value(attrs, "kind", kind) {
            return Some(kind);
        }
    }
    None
}

fn has_xml_attr_value(attrs: &str, name: &str, expected: &str) -> bool {
    let needle = format!("{name}=\"");
    let lower = attrs.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(pos) = lower[cursor..].find(&needle) {
        let start = cursor + pos;
        let boundary_ok = start == 0 || attrs.as_bytes()[start - 1].is_ascii_whitespace();
        let value_start = start + needle.len();
        if boundary_ok {
            if let Some(end_rel) = lower[value_start..].find('"') {
                if &lower[value_start..value_start + end_rel] == expected {
                    return true;
                }
            }
        }
        cursor = value_start;
    }
    false
}

pub(crate) fn is_claude_repl_event_text(text: &str) -> bool {
    claude_repl_event_kind(text).is_some()
}

pub(crate) fn message_text(message: &SessionChatMessage) -> String {
    message
        .blocks
        .iter()
        .filter_map(|block| match block {
            SessionChatBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("")
        .trim()
        .to_string()
}

fn leading_tag_name(normalized: &str) -> Option<&str> {
    let rest = normalized.strip_prefix('<')?;
    let first = rest.chars().next()?;
    if !first.is_ascii_lowercase() {
        return None;
    }
    let end = rest
        .find(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-'))
        .unwrap_or(rest.len());
    if end == 0 {
        return None;
    }
    let terminator = rest[end..].chars().next();
    match terminator {
        None => Some(&rest[..end]),
        Some(ch) if ch.is_whitespace() || ch == '>' => Some(&rest[..end]),
        Some(_) => None,
    }
}

pub(crate) fn is_known_harness_injected_user_turn_text(text: &str) -> bool {
    if is_claude_repl_event_text(text) {
        return true;
    }
    let normalized = text.trim().to_lowercase();
    if normalized.is_empty() {
        return false;
    }
    if let Some(tag) = leading_tag_name(&normalized) {
        if KNOWN_HARNESS_TAG_NAMES.contains(&tag) {
            return true;
        }
    }
    HARNESS_INJECTED_TURN_PREFIXES
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
}

/// CDXC:SessionChat 2026-10-20 WHY:
/// Claude compacts an idle session before its prompt cache expires and prints "Compacted while idle, before the prompt cache expired" on screen, recording it only as a `notice` informational row. With no transcript row the chat kept the screen's line as a live preview, drawn inside the finished turn's fold above its reply. Kept as a system row, it retires that preview, and the chat core draws it as the compaction status after the reply (`is_context_compaction_record`).
fn claude_idle_compaction_notice(record: &Map<String, Value>) -> bool {
    record.get("level").and_then(Value::as_str) == Some("notice")
        && record
            .get("content")
            .and_then(Value::as_str)
            .is_some_and(|content| content.trim_start().starts_with("Compacted while idle"))
}

pub fn is_noise_message(message: &SessionChatMessage) -> bool {
    if message.role != SessionChatRole::User && message.role != SessionChatRole::System {
        return false;
    }
    if message.blocks.iter().any(|block| {
        matches!(
            block,
            SessionChatBlock::ToolCall { .. } | SessionChatBlock::ToolResult { .. }
        )
    }) {
        return false;
    }
    is_known_harness_injected_user_turn_text(&message_text(message))
}

// ---------------------------------------------------------------------------
// Turn lifecycle decoders (upstream chat spec §3)
// ---------------------------------------------------------------------------

const CLAUDE_TERMINAL_STOP_REASONS: &[&str] =
    &["end_turn", "max_tokens", "stop_sequence", "refusal"];
// NOTE: 'tool_use' is deliberately ABSENT — it is mid-turn.

fn assistant_has_renderable_content(message: Option<&Map<String, Value>>) -> bool {
    let content = message.and_then(|inner| inner.get("content"));
    match content {
        Some(Value::String(text)) => !text.trim().is_empty(),
        Some(Value::Array(items)) => items.iter().any(|item| {
            let Some(record) = item.as_object() else {
                return false;
            };
            match record.get("type").and_then(Value::as_str) {
                Some("text") => record
                    .get("text")
                    .and_then(Value::as_str)
                    .is_some_and(|text| !text.trim().is_empty()),
                Some("thinking" | "redacted_thinking") => true,
                _ => false,
            }
        }),
        _ => false,
    }
}

fn assistant_has_tool_use(message: Option<&Map<String, Value>>) -> bool {
    let Some(Value::Array(items)) = message.and_then(|inner| inner.get("content")) else {
        return false;
    };
    items.iter().any(|item| {
        item.as_object()
            .and_then(|record| record.get("type"))
            .and_then(Value::as_str)
            == Some("tool_use")
    })
}

pub fn decode_claude_turn_lifecycle(
    line: &str,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    decode_claude_turn_lifecycle_record(&parse_json_object(line)?, fallback_id)
}

/// Same as [`decode_claude_turn_lifecycle`] for a record the caller already parsed.
pub(crate) fn decode_claude_turn_lifecycle_record(
    record: &Map<String, Value>,
    fallback_id: &str,
) -> Option<SessionChatTurnLifecycle> {
    // A message written again after a compaction started or ended its turn the first time.
    if is_repeated_row(record) {
        return None;
    }
    let message = record.get("message").and_then(Value::as_object);
    let timestamp = parse_timestamp(record.get("timestamp"));

    // CDXC:SessionChat 2026-09-16 WHY:
    // Claude records a plain /compact user turn but no assistant end_turn afterward, leaving queued prompts held forever despite an idle terminal.
    // The screen marker holds the queue during compaction, and only a manual boundary settles the prior turn; automatic compaction continues the active response.
    if record.get("type").and_then(Value::as_str) == Some("system")
        && record.get("subtype").and_then(Value::as_str) == Some("compact_boundary")
        && record
            .get("compactMetadata")
            .and_then(|metadata| metadata.get("trigger"))
            .and_then(Value::as_str)
            == Some("manual")
    {
        return Some(SessionChatTurnLifecycle {
            state: SessionChatTurnLifecycleState::Completed,
            turn_id: extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
            timestamp,
        });
    }

    // 1. Interrupt beats everything.
    if let Some(interrupted_message_id) = claude_interrupted_message_id(record) {
        return Some(SessionChatTurnLifecycle {
            state: SessionChatTurnLifecycleState::Interrupted,
            turn_id: interrupted_message_id,
            timestamp,
        });
    }
    if claude_interrupt_marker_row(record) {
        return Some(SessionChatTurnLifecycle {
            state: SessionChatTurnLifecycleState::Interrupted,
            turn_id: extract_string(record.get("uuid")).unwrap_or_else(|| fallback_id.to_string()),
            timestamp,
        });
    }

    // 2. Assistant rows.
    if record.get("type").and_then(Value::as_str) == Some("assistant") {
        let stop_reason = message
            .and_then(|inner| inner.get("stop_reason"))
            .and_then(Value::as_str);
        // CDXC:SessionChat 2026-09-09 WHY:
        // Claude streams text and thinking with an explicit null stop_reason before later tool calls or end_turn; treating null as a historical missing field folds live subagent work immediately.
        let stop_reason_absent = message.is_none_or(|inner| !inner.contains_key("stop_reason"));
        let is_terminal = stop_reason
            .is_some_and(|reason| CLAUDE_TERMINAL_STOP_REASONS.contains(&reason))
            || (stop_reason_absent
                && assistant_has_renderable_content(message)
                && !assistant_has_tool_use(message)); // ← tool_use-is-not-terminal rule
        if is_terminal {
            return Some(SessionChatTurnLifecycle {
                state: SessionChatTurnLifecycleState::Completed,
                turn_id: extract_string(record.get("uuid"))
                    .or_else(|| extract_string(message.and_then(|inner| inner.get("id"))))
                    .unwrap_or_else(|| fallback_id.to_string()),
                timestamp,
            });
        }
        return None; // NOT a boundary; do NOT settle.
    }

    // 3. User rows — possible new generation.
    if record.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    let decoded = decode_claude_transcript_record(record, fallback_id)?;
    if decoded.role != SessionChatRole::User || decoded.blocks.iter().any(is_tool_result_block) {
        return None; // tool-result user rows continue the ACTIVE turn
    }
    if is_noise_message(&decoded) {
        return None; // harness noise is not a new generation
    }
    if crate::session_chat_terminal_activity::transcript_message_starts_session_chat_activity(
        Some("claude"),
        &decoded,
    ) {
        // /compact starts screen-owned work, not an assistant generation, including when Claude declines it because there are not enough messages.
        return None;
    }
    Some(SessionChatTurnLifecycle {
        state: SessionChatTurnLifecycleState::Working,
        turn_id: decoded.id,
        timestamp,
    })
}

// ---------------------------------------------------------------------------
// Claude Code's pasted-content envelope
// ---------------------------------------------------------------------------

const CLAUDE_PASTED_CONTENT_OPEN: &str = "<pasted_content id=\"";
const CLAUDE_PASTED_CONTENT_CLOSE: &str = "</pasted_content";

/*
CDXC:SessionChat 2026-09-20 WHY:
Chat delivers every multi-line or long single-line send as a bracketed paste (`build_session_chat_paste_bytes`), and Claude Code records the submitted prompt with each pasted span wrapped in `<pasted_content id="ab12">` … `</pasted_content id="ab12">`, escaping a literal tag spelling inside the body by slipping a backslash in behind the `<`.
Those tags exist only to tell the model where the clipboard text began: Claude Code's own TUI shows the collapsed `[Pasted text #1 …]` placeholder and never prints them, so a transcript that renders the row verbatim put markup the user never typed into their own chat bubble and left the optimistic echo unmatched against the row it belongs to.
Unwrap the envelope for user rows only; assistant text is never wrapped.
*/
pub(crate) fn strip_claude_pasted_content_envelopes(text: &str) -> String {
    if !text.contains(CLAUDE_PASTED_CONTENT_OPEN) {
        return text.to_string();
    }
    let mut unwrapped = String::with_capacity(text.len());
    let mut rest = text;
    let mut envelopes = 0usize;
    while let Some(open_at) = rest.find(CLAUDE_PASTED_CONTENT_OPEN) {
        let after_open = &rest[open_at + CLAUDE_PASTED_CONTENT_OPEN.len()..];
        let Some(id_end) = after_open.find("\">") else {
            break;
        };
        let id = &after_open[..id_end];
        let body = &after_open[id_end + "\">".len()..];
        let Some((pasted, after_close)) = split_claude_pasted_content_body(body, id) else {
            break;
        };
        unwrapped.push_str(&rest[..open_at]);
        unwrapped.push_str(&unescape_claude_pasted_content(pasted));
        rest = after_close;
        envelopes += 1;
    }
    if envelopes == 0 {
        return text.to_string();
    }
    unwrapped.push_str(rest);
    // The envelope carries its own padding newlines around the prompt.
    unwrapped.trim().to_string()
}

/// Splits `body` at the close tag that matches `id`, returning the pasted text
/// and everything after the tag. A body carrying the tag spelling has it
/// escaped, so the first well-formed close is the real one.
fn split_claude_pasted_content_body<'a>(body: &'a str, id: &str) -> Option<(&'a str, &'a str)> {
    let close_with_id = format!(" id=\"{id}\">");
    let mut searched = 0usize;
    while let Some(relative) = body[searched..].find(CLAUDE_PASTED_CONTENT_CLOSE) {
        let close_at = searched + relative;
        let tail = &body[close_at + CLAUDE_PASTED_CONTENT_CLOSE.len()..];
        if let Some(after_close) = tail
            .strip_prefix('>')
            .or_else(|| tail.strip_prefix(close_with_id.as_str()))
        {
            let pasted = &body[..close_at];
            let pasted = pasted.strip_prefix('\n').unwrap_or(pasted);
            let pasted = pasted.strip_suffix('\n').unwrap_or(pasted);
            return Some((pasted, after_close));
        }
        searched = close_at + CLAUDE_PASTED_CONTENT_CLOSE.len();
    }
    None
}

/// Claude Code escapes a literal tag spelling inside a pasted body by slipping
/// a backslash in behind the `<`, so `<\pasted_content` is text the user typed.
fn unescape_claude_pasted_content(pasted: &str) -> String {
    pasted
        .replace("<\\/pasted_content", "</pasted_content")
        .replace("<\\pasted_content", "<pasted_content")
}

fn unwrap_claude_pasted_content_block(block: SessionChatBlock) -> SessionChatBlock {
    match block {
        SessionChatBlock::Text { text } => text_block(strip_claude_pasted_content_envelopes(&text)),
        other => other,
    }
}

// ---------------------------------------------------------------------------
// Reverse tail reader (upstream chat spec §4)
// ---------------------------------------------------------------------------
