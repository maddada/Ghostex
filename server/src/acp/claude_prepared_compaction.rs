//! Background compaction for a Native Claude chat: the transcript side. Reads Claude Code's own
//! session transcript to find where a copy can be cut, writes that copy, checks the copy was
//! compacted and is still unused, and lists the source's rows after the cut to add to the copy.
//!
//! Plain functions over JSON lines with no Ghostex state, so the host (driver_claude_background_compaction.rs)
//! and a measuring harness can share them.
//!
//! Ported from T3 Code (https://github.com/pingdotgg/t3code, apps/server/src/orchestration-v2/
//! Adapters/claudePreparedCompaction.ts and BackgroundCompaction.ts), MIT License,
//! Copyright (c) 2026 T3 Tools Inc. The licence text is kept in THIRD_PARTY_NOTICES.md.
//!
//! WHY: Claude Code's transcript format is not documented. Anything this does not recognise
//! returns `None`, and the caller then compacts the normal way instead of losing turns.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use crate::acp::claude_in_place_compaction::is_compaction_row;

/// How far towards the compaction point a chat must be before a summary is prepared beside it.
pub(crate) const START_RATIO: f64 = 0.65;

/// The title the copy carries, so Claude's own session list and Ghostex can tell it apart.
pub(crate) const COPY_TITLE: &str = "Ghostex (background compaction)";

pub(super) const CHAIN_TYPES: [&str; 4] = ["user", "assistant", "attachment", "system"];

/// What the message about to be sent is, for [`apply_decision`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MessageKind {
    /// A bare `/compact`.
    Compact,
    /// Any other slash command, such as `/compact <focus>`: never takes the copy.
    OtherSlash,
    Normal,
}

impl MessageKind {
    pub(crate) fn of(text: &str, has_images: bool) -> Self {
        let trimmed = text.trim();
        if !has_images && trimmed == "/compact" {
            Self::Compact
        } else if trimmed.starts_with('/') {
            Self::OtherSlash
        } else {
            Self::Normal
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ApplyDecision {
    /// The user asked for `/compact`: switch to the copy instead of compacting.
    Command,
    /// This message would carry the chat past the compaction point: switch to the copy first.
    Due,
    /// The copy plus what came after it would not fit: drop it.
    DoesNotFit,
    /// Not yet.
    Later,
}

/// Whether a chat using `used` tokens of a `threshold` compaction point is far enough along to
/// prepare a summary beside it.
pub(crate) fn should_prepare(used: u64, threshold: u64) -> bool {
    threshold > 0 && used as f64 >= START_RATIO * threshold as f64
}

/// Whether the next message switches to the prepared copy. `latest` and `previous` are the
/// context sizes after the last two turns; the next turn is assumed to grow as much as the last.
pub(crate) fn apply_decision(
    message: MessageKind,
    latest: Option<u64>,
    previous: Option<u64>,
    threshold: Option<u64>,
    after_tokens: u64,
    tokens_at_cut: u64,
) -> ApplyDecision {
    if message == MessageKind::OtherSlash {
        return ApplyDecision::Later;
    }
    let (Some(latest), Some(threshold)) = (latest, threshold) else {
        return ApplyDecision::Later;
    };
    let tail = latest.saturating_sub(tokens_at_cut);
    if after_tokens + tail >= threshold {
        return ApplyDecision::DoesNotFit;
    }
    if message == MessageKind::Compact {
        return ApplyDecision::Command;
    }
    let Some(previous) = previous else {
        return ApplyDecision::Later;
    };
    let growth = latest.saturating_sub(previous);
    if latest + growth >= threshold {
        ApplyDecision::Due
    } else {
        ApplyDecision::Later
    }
}

pub(super) fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub(super) fn uuid_of(entry: &Value) -> Option<&str> {
    str_field(entry, "uuid")
}

fn is_sidechain(entry: &Value) -> bool {
    entry.get("isSidechain") == Some(&Value::Bool(true))
}

pub(super) fn is_chain_entry(entry: &Value) -> bool {
    uuid_of(entry).is_some()
        && str_field(entry, "type").is_some_and(|kind| CHAIN_TYPES.contains(&kind))
        && !is_sidechain(entry)
}

fn is_compaction_entry(entry: &Value) -> bool {
    (str_field(entry, "type") == Some("system")
        && str_field(entry, "subtype") == Some("compact_boundary"))
        || is_compaction_row(entry)
}

fn content_blocks(entry: &Value) -> &[Value] {
    entry
        .pointer("/message/content")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
}

/// The ids of the tool calls (`tool_use`) or of the calls answered (`tool_result`) in a row.
fn block_ids(entry: &Value, result: bool) -> Vec<String> {
    let (kind, key) = if result {
        ("tool_result", "tool_use_id")
    } else {
        ("tool_use", "id")
    };
    content_blocks(entry)
        .iter()
        .filter(|block| str_field(block, "type") == Some(kind))
        .filter_map(|block| str_field(block, key).map(str::to_string))
        .collect()
}

/// A tool result, or an assistant message that ended without calling a tool.
#[cfg_attr(not(test), allow(dead_code))]
fn is_completed_entry(entry: &Value) -> bool {
    match str_field(entry, "type") {
        Some("user") => !block_ids(entry, true).is_empty(),
        Some("assistant") => entry
            .pointer("/message/stop_reason")
            .and_then(Value::as_str)
            .is_some_and(|reason| reason != "tool_use"),
        _ => false,
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn assistant_message_id(entry: &Value) -> Option<&str> {
    (str_field(entry, "type") == Some("assistant"))
        .then(|| entry.pointer("/message/id").and_then(Value::as_str))
        .flatten()
}

/// Every JSON row of a transcript; `None` when a row is not JSON. A running writer may still be
/// writing the last line, so `live` drops an unfinished final line instead.
pub(crate) fn parse_transcript(text: &str, live: bool) -> Option<Vec<Value>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let last = lines.len().saturating_sub(1);
    let mut entries = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(entry) if entry.is_object() => entries.push(entry),
            Ok(_) => return None,
            Err(_) if live && index == last => break,
            Err(_) => return None,
        }
    }
    Some(entries)
}

/// The active branch from its first row to the newest one, following `parentUuid`. Rows such as
/// progress can sit between two chain rows; the walk passes through them without keeping them.
/// Claude names the first writing of a call as the parent of a kept result it wrote again after a
/// compaction (`copyOf`), which leads back into the compacted messages; the walk takes the call's
/// own copy instead.
fn active_chain(entries: &[Value]) -> Option<Vec<&Value>> {
    let mut by_uuid: HashMap<&str, &Value> = HashMap::new();
    let mut copies: HashMap<&str, &str> = HashMap::new();
    let mut head: Option<&Value> = None;
    for entry in entries {
        let Some(uuid) = uuid_of(entry) else {
            continue;
        };
        if is_sidechain(entry) {
            continue;
        }
        by_uuid.insert(uuid, entry);
        if let Some(original) = str_field(entry, "copyOf") {
            copies.insert(original, uuid);
        }
        if is_chain_entry(entry) {
            head = Some(entry);
        }
    }
    let mut chain = Vec::new();
    let mut steps = 0usize;
    let mut current = head;
    while let Some(entry) = current {
        if is_chain_entry(entry) {
            chain.push(entry);
        }
        steps += 1;
        if steps > by_uuid.len() {
            return None;
        }
        match entry.get("parentUuid") {
            None | Some(Value::Null) => break,
            Some(Value::String(parent)) => {
                let parent = str_field(entry, "copyOf")
                    .and_then(|_| copies.get(parent.as_str()).copied())
                    .unwrap_or(parent);
                current = Some(by_uuid.get(parent)?);
            }
            Some(_) => return None,
        }
    }
    chain.reverse();
    Some(chain)
}

fn compacted_after(entries: &[Value], uuid: &str) -> bool {
    match entries
        .iter()
        .position(|entry| uuid_of(entry) == Some(uuid))
    {
        None => true,
        Some(index) => entries[index + 1..].iter().any(is_compaction_entry),
    }
}

/// The newest completed row on the session's active branch, where a copy can be cut: every tool
/// call up to it has its result, so the rows after it never carry a result whose call the summary
/// replaced. `None` when there is none, or the chat compacted after it.
///
/// CDXC:AgentProviders 2026-12-30 WHY:
/// User: "why is compacting taking so long? ... I have quick compact enabled." A message's results
/// were never the cut when it made several calls, and a busy Claude makes several in nearly every
/// message, so such a chat went on without a summary until Claude had to write one with everybody
/// waiting: in the slow automatic compactions of 27 to 30 December that had room for a summary, a
/// median 3% of the steps could be the cut, against 17% in the quick ones. Claude Code 2.1.358 continues the
/// chain from the last result of such a message, whether it wrote its calls one after another or
/// side by side (5,658 of 5,701 messages looked at), so that result is a cut too, once the next
/// message shows that the calls are complete.
///
/// Reference in-memory version kept for unit-test parity checks alongside [`copy_rows`],
/// [`is_unused_compacted_copy_entries`], and [`holds_only_the_copy`]; production Quick Compact
/// uses the streaming equivalents in `claude_prepared_compaction_stream.rs`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn cut_point(transcript: &str) -> Option<String> {
    let entries = parse_transcript(transcript, true)?;
    let chain = active_chain(&entries)?;
    let position: HashMap<*const Value, usize> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| (entry as *const Value, index))
        .collect();
    let chain_messages: HashSet<&str> = chain
        .iter()
        .filter_map(|entry| assistant_message_id(entry))
        .collect();
    // A message with several calls can still be adding one while the first has its result, so its
    // last result is the cut only once the next message is there.
    let mut calls_of: HashMap<&str, HashSet<String>> = HashMap::new();
    for entry in &entries {
        if is_sidechain(entry) {
            continue;
        }
        if let Some(id) = assistant_message_id(entry) {
            calls_of
                .entry(id)
                .or_default()
                .extend(block_ids(entry, false));
        }
    }
    let parallel_calls: HashSet<String> = calls_of
        .values()
        .filter(|ids| ids.len() > 1)
        .flat_map(|ids| ids.iter().cloned())
        .collect();
    let mut answered: HashSet<String> = HashSet::new();
    let mut open: HashSet<String> = HashSet::new();
    let mut read = 0usize;
    let mut cut: Option<&Value> = None;
    let mut group_end: Option<(&Value, Option<&str>)> = None;
    let mut calls_message: Option<&str> = None;
    for entry in &chain {
        let at = *position.get(&(*entry as *const Value))?;
        while read <= at {
            let seen = &entries[read];
            read += 1;
            if is_sidechain(seen) {
                continue;
            }
            answered.extend(block_ids(seen, true));
            if assistant_message_id(seen).is_some_and(|id| chain_messages.contains(id)) {
                open.extend(block_ids(seen, false));
            }
        }
        if let Some(id) = assistant_message_id(entry) {
            if let Some((end, _)) = group_end.take_if(|(_, message)| *message != Some(id)) {
                let own = calls_of.get(id);
                let left = |call: &String| {
                    !answered.contains(call) && !own.is_some_and(|own| own.contains(call))
                };
                if !open.iter().any(left) {
                    cut = Some(end);
                }
            }
            calls_message = Some(id);
        }
        open.extend(block_ids(entry, false));
        open.retain(|id| !answered.contains(id));
        if !open.is_empty() {
            group_end = None;
        }
        let parallel_result = block_ids(entry, true)
            .iter()
            .any(|id| parallel_calls.contains(id));
        if open.is_empty() && is_completed_entry(entry) {
            if parallel_result {
                group_end = Some((entry, calls_message));
            } else {
                cut = Some(entry);
                group_end = None;
            }
        }
    }
    let cut_uuid = uuid_of(cut?)?;
    (!compacted_after(&entries, cut_uuid)).then(|| cut_uuid.to_string())
}

/// The copy's rows: every conversation row of the source up to and including `cut`, renamed to
/// `copy_session_id`, with background tasks the source owns detached (only the source session
/// can still be told how they ended), then the copy's title. `None` when the cut is not there.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn copy_rows(source: &str, cut: &str, copy_session_id: &str) -> Option<String> {
    let entries = parse_transcript(source, true)?;
    let cut_index = entries
        .iter()
        .position(|entry| uuid_of(entry) == Some(cut))?;
    let source_session = str_field(&entries[cut_index], "sessionId")?.to_string();
    let mut out = String::new();
    for entry in &entries[..=cut_index] {
        if !is_chain_entry(entry) {
            continue;
        }
        let mut row = entry.clone();
        row["sessionId"] = json!(copy_session_id);
        if let Some(result) = row.get_mut("toolUseResult").and_then(Value::as_object_mut) {
            result.remove("backgroundTaskId");
        }
        out.push_str(&serde_json::to_string(&row).ok()?);
        out.push('\n');
    }
    let title = json!({
        "type": "custom-title",
        "customTitle": COPY_TITLE,
        "sessionId": copy_session_id,
        "forkedFrom": { "sessionId": source_session, "messageUuid": cut },
    });
    out.push_str(&title.to_string());
    out.push('\n');
    Some(out)
}

/// Whether already-parsed copy rows hold a finished compaction after the cut and nothing else:
/// no reply, no queued message. A copy something else wrote to is never adopted or deleted.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn is_unused_compacted_copy_entries(entries: &[Value], cut: &str) -> bool {
    let Some(after) = rows_after_cut(entries, cut) else {
        return false;
    };
    let Some(boundary) = after.iter().rposition(|entry| {
        str_field(entry, "type") == Some("system")
            && str_field(entry, "subtype") == Some("compact_boundary")
    }) else {
        return false;
    };
    let summarized = after[boundary + 1..].iter().any(|entry| {
        is_chain_entry(entry) && entry.get("isCompactSummary") == Some(&Value::Bool(true))
    });
    summarized && is_untouched_copy(entries, after)
}

/// Whether the copy holds a finished compaction after the cut and nothing else: no reply, no
/// queued message. A copy something else wrote to is never adopted or deleted.
pub(crate) fn is_unused_compacted_copy(copy: &str, cut: &str) -> bool {
    let Some(entries) = parse_transcript(copy, false) else {
        return false;
    };
    is_unused_compacted_copy_entries(&entries, cut)
}

/// Whether the file is still only what Ghostex and the copy's own /compact wrote, compacted or
/// not, so it can be deleted. The process compacting it may have been cut off mid-line.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn holds_only_the_copy(copy: &str, cut: &str) -> bool {
    parse_transcript(copy, true).is_some_and(|entries| {
        rows_after_cut(&entries, cut).is_some_and(|after| is_untouched_copy(&entries, after))
    })
}

fn rows_after_cut<'a>(entries: &'a [Value], cut: &str) -> Option<&'a [Value]> {
    let index = entries
        .iter()
        .position(|entry| uuid_of(entry) == Some(cut))?;
    Some(&entries[index + 1..])
}

pub(super) fn is_copy_title(entry: &Value) -> bool {
    str_field(entry, "type") == Some("custom-title")
        && str_field(entry, "customTitle") == Some(COPY_TITLE)
}

/// How Claude tells a copy that the chat's background command or agent is not running in it.
pub(super) const LOST_TASK: &str = "<task-notification>";

fn is_untouched_copy(entries: &[Value], after: &[Value]) -> bool {
    entries.iter().any(is_copy_title) && is_untouched_after(after)
}

pub(super) fn is_untouched_after(after: &[Value]) -> bool {
    after.iter().all(|entry| {
        if is_sidechain(entry) {
            return true;
        }
        match str_field(entry, "type") {
            Some("assistant") => {
                entry.pointer("/message/model").and_then(Value::as_str) == Some("<synthetic>")
            }
            Some("user") => {
                if entry.get("isCompactSummary") == Some(&Value::Bool(true))
                    || entry.get("isMeta") == Some(&Value::Bool(true))
                {
                    return true;
                }
                entry
                    .pointer("/message/content")
                    .and_then(Value::as_str)
                    .is_some_and(|text| {
                        text.starts_with("<local-command")
                            || text.starts_with("<command-name>/compact</command-name>")
                            || text.starts_with("<command-message>")
                            || text.starts_with(LOST_TASK)
                    })
            }
            // Claude in stream-json mode records the copy's own /compact as an enqueue with
            // no text, and the notice of a lost task with its text; any other queued text is
            // someone else's message.
            Some("queue-operation") => {
                str_field(entry, "operation") != Some("enqueue")
                    || str_field(entry, "content")
                        .is_none_or(|text| text == "/compact" || text.starts_with(LOST_TASK))
            }
            _ => true,
        }
    })
}

/// The compacted copy's file as the chat takes it over: the source's rows after the cut added,
/// and the source's newest titles in place of the copy's own, which would otherwise rename the
/// chat. `None` when [`tail_lines`] cannot carry the rows over.
pub(crate) fn adopted_copy(
    source: &str,
    copy: &str,
    cut: &str,
    source_session_id: &str,
    copy_session_id: &str,
) -> Option<String> {
    let tail = tail_lines(source, copy, cut, source_session_id, copy_session_id)?;
    let source_entries = parse_transcript(source, false)?;
    let mut lines = Vec::new();
    for line in copy.lines().filter(|line| !line.trim().is_empty()) {
        if !is_copy_title(&serde_json::from_str(line).ok()?) {
            lines.push(line.to_string());
        }
    }
    lines.extend(tail);
    for kind in ["custom-title", "ai-title"] {
        if let Some(title) = source_entries
            .iter()
            .rev()
            .find(|entry| str_field(entry, "type") == Some(kind))
        {
            let mut title = title.clone();
            title["sessionId"] = json!(copy_session_id);
            lines.push(title.to_string());
        }
    }
    let mut text = lines.join("\n");
    text.push('\n');
    Some(text)
}

/// The lines that carry the source's rows after `cut` onto the compacted copy, or `None` when the
/// source no longer continues from the cut (compacted, rewound onto another branch) or a row is
/// one this does not understand. Rows keep their ids, as Claude's own `--fork-session` does; the
/// first one is re-parented onto the copy's newest row.
pub(crate) fn tail_lines(
    source: &str,
    copy: &str,
    cut: &str,
    source_session_id: &str,
    copy_session_id: &str,
) -> Option<Vec<String>> {
    let source_entries = parse_transcript(source, false)?;
    let copy_entries = parse_transcript(copy, false)?;
    if !is_unused_compacted_copy(copy, cut) {
        return None;
    }
    let chain = active_chain(&source_entries)?;
    if !chain.iter().any(|entry| uuid_of(entry) == Some(cut))
        || compacted_after(&source_entries, cut)
    {
        return None;
    }
    let copy_head = uuid_of(
        copy_entries
            .iter()
            .rev()
            .find(|entry| is_chain_entry(entry))?,
    )?;
    let cut_index = source_entries
        .iter()
        .position(|entry| uuid_of(entry) == Some(cut))?;
    // Every row after the cut must hang off the cut or a row already taken: a row on another
    // branch (a rewind) cannot be placed.
    let mut reachable: HashSet<&str> = HashSet::from([cut]);
    let mut tail: Vec<&Value> = Vec::new();
    for entry in &source_entries[cut_index + 1..] {
        if !is_chain_entry(entry) {
            continue;
        }
        if str_field(entry, "sessionId") != Some(source_session_id) {
            return None;
        }
        let parent = entry.get("parentUuid").and_then(Value::as_str)?;
        if !reachable.contains(parent) {
            return None;
        }
        reachable.insert(uuid_of(entry)?);
        tail.push(entry);
    }
    if let Some(head) = chain.last() {
        if !tail.is_empty() && !tail.iter().any(|entry| uuid_of(entry) == uuid_of(head)) {
            return None;
        }
    }
    // Each call in the tail gets exactly one result after it and no row repeats, or the copy would
    // not load the way Claude expects. A call a Stop cut off falls back too.
    let mut calls: HashSet<String> = HashSet::new();
    let mut results: HashSet<String> = HashSet::new();
    let mut uuids: HashSet<&str> = HashSet::new();
    for entry in &tail {
        if !uuids.insert(uuid_of(entry)?) {
            return None;
        }
        for id in block_ids(entry, false) {
            if !calls.insert(id) {
                return None;
            }
        }
        for id in block_ids(entry, true) {
            if !calls.contains(&id) || !results.insert(id) {
                return None;
            }
        }
    }
    if results.len() != calls.len() {
        return None;
    }
    let mut lines = Vec::with_capacity(tail.len() + 1);
    for entry in &tail {
        let mut row = (*entry).clone();
        let object = row.as_object_mut()?;
        object.remove("logicalParentUuid");
        object.insert("sessionId".to_string(), json!(copy_session_id));
        if object.get("parentUuid").and_then(Value::as_str) == Some(cut) {
            object.insert("parentUuid".to_string(), json!(copy_head));
        }
        lines.push(serde_json::to_string(&row).ok()?);
    }
    // Claude resumes at the newest `last-prompt` leaf when the copy has one.
    if let Some(last) = tail.last().and_then(|entry| uuid_of(entry)) {
        if copy_entries
            .iter()
            .any(|entry| str_field(entry, "type") == Some("last-prompt"))
        {
            lines.push(
                json!({ "type": "last-prompt", "leafUuid": last, "sessionId": copy_session_id })
                    .to_string(),
            );
        }
    }
    Some(lines)
}

#[cfg(test)]
#[path = "claude_prepared_compaction_tests.rs"]
mod tests;
