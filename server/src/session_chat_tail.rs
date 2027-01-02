use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use serde_json::{Map, Value};

use crate::session_chat::*;
use crate::session_chat_branch::{
    remember_session_chat_branch_boundary, session_chat_branch_boundary, ActiveBranchScan,
    BranchVerdict,
};
use crate::session_chat_decode_commandcode::{
    decode_commandcode_transcript_entry_record_with_pictures,
    decode_commandcode_turn_lifecycle_record,
};
use crate::session_chat_decode_pi::{
    decode_pi_transcript_entry_record_with_pictures, decode_pi_turn_lifecycle_record,
};
use crate::session_chat_tail_growth::TailGrowth;

// ---------------------------------------------------------------------------
// Shared primitives (upstream chat spec §1)
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct SessionChatTailFileResult {
    pub(crate) codex_stats: crate::session_chat_codex_stats::CodexSessionStats,
    pub messages: Vec<SessionChatMessage>,
    pub lifecycle: Option<SessionChatTurnLifecycle>,
    pub consumed_to: u64,
    pub has_more: bool,
    pub before_offset: u64,
    pub malformed_record_count: usize,
    pub oversized_record_count: usize,
    /*
    CDXC:SessionChat 2026-08-19:
    Prompts still sitting in the agent's queue at `consumed_to`, oldest first,
    as `(normalized text, message id)`. The follower seeds the append stream
    with these after every snapshot: `rebase` clears the forward state, so
    without the hand-off the release row that lands a second later has nothing
    to retract and the "Queued" label sticks forever.
    */
    pub outstanding_queued_prompts: Vec<(String, String)>,
    /*
    CDXC:SessionChat 2026-09-02:
    `uuid` of the newest ACTIVE-branch row in the window. The follower seeds its
    append stream with it: a prompt that names something else as its parent is a
    rewind, and the pruned window that answers it can only come from a fresh
    snapshot. `None` for every agent whose transcript is not a tree.
    */
    pub newest_tree_row_id: Option<String>,
    /// A Codex rollout's Thought row still open at the end of the window, for the append stream
    /// to keep adding to (`session_chat_codex_thoughts.rs`); `None` for every other transcript.
    pub(crate) codex_thoughts: Option<crate::session_chat_codex_thoughts::CodexThoughtStretch>,
    /// Monotonic timestamp floor at `consumed_to`, seeded into the append stream after every
    /// snapshot so both `last` and pre-compaction state survive across the snapshot boundary.
    pub(crate) timestamp_floor: TranscriptTimestampFloor,
    /// Set when rows added to the file later can be put behind these without reading them again
    /// (`session_chat_tail_growth.rs`).
    pub(crate) growth: Option<TailGrowth>,
}

pub(crate) struct TailLineAccumulator {
    // Reverse-ordered parts of the line currently being assembled.
    parts: Vec<Vec<u8>>,
    pub(crate) bytes: usize,
    pub(crate) oversized: bool,
}

impl TailLineAccumulator {
    pub(crate) fn new() -> Self {
        Self {
            parts: Vec::new(),
            bytes: 0,
            oversized: false,
        }
    }

    pub(crate) fn retain_part(&mut self, part: &[u8], oversized_record_count: &mut usize) {
        if self.oversized {
            return;
        }
        self.bytes += part.len();
        if self.bytes > MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES {
            self.parts.clear();
            self.oversized = true;
            *oversized_record_count += 1;
        } else {
            self.parts.push(part.to_vec());
        }
    }

    pub(crate) fn take_line(&mut self) -> Option<String> {
        let mut bytes: Vec<u8> = Vec::with_capacity(self.bytes);
        for part in self.parts.iter().rev() {
            bytes.extend_from_slice(part);
        }
        self.reset();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
        if bytes.is_empty() {
            return None;
        }
        Some(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub(crate) fn reset(&mut self) {
        self.parts.clear();
        self.bytes = 0;
        self.oversized = false;
    }
}

/// Maximum extra bytes and lines scanned backwards past the message page window solely to
/// recover a Codex `usage` record when a long tool burst pushes it earlier.
/// Active turn lifecycle is tracked independently of this budget (using `extra_scan_bytes_may_match`
/// and `LIFECYCLE_CHECKPOINTS`) so long active turns with >1,000 tool rows never lose `Working`.
const EXTRA_BACKWARD_SCAN_MAX_BYTES: u64 = 4 * 1024 * 1024;
const EXTRA_BACKWARD_SCAN_MAX_LINES: usize = 1_000;
const LIFECYCLE_CHECKPOINT_CAP: usize = 256;
const LIFECYCLE_CHECKPOINT_SAMPLE_BYTES: usize = 64;

#[derive(Clone, PartialEq, Eq, Hash)]
struct LifecycleCheckpointKey {
    path: PathBuf,
    decoder_addr: usize,
}

#[derive(Clone)]
struct LifecycleCheckpoint {
    identity: String,
    prefix_len: u64,
    head_sample: Vec<u8>,
    tail_sample: Vec<u8>,
    lifecycle: Option<SessionChatTurnLifecycle>,
    used: Instant,
}

fn lifecycle_checkpoints() -> &'static Mutex<HashMap<LifecycleCheckpointKey, LifecycleCheckpoint>> {
    static CHECKPOINTS: OnceLock<Mutex<HashMap<LifecycleCheckpointKey, LifecycleCheckpoint>>> =
        OnceLock::new();
    CHECKPOINTS.get_or_init(Default::default)
}

fn load_lifecycle_checkpoint(
    path: &Path,
    decoder: SessionChatLifecycleDecoder,
) -> Option<LifecycleCheckpoint> {
    let key = LifecycleCheckpointKey {
        path: path.to_path_buf(),
        decoder_addr: decoder as usize,
    };
    let mut guard = lifecycle_checkpoints().lock().ok()?;
    let entry = guard.get_mut(&key)?;
    entry.used = Instant::now();
    Some(entry.clone())
}

fn store_lifecycle_checkpoint(
    path: &Path,
    decoder: SessionChatLifecycleDecoder,
    checkpoint: LifecycleCheckpoint,
) {
    let key = LifecycleCheckpointKey {
        path: path.to_path_buf(),
        decoder_addr: decoder as usize,
    };
    let Ok(mut guard) = lifecycle_checkpoints().lock() else {
        return;
    };
    guard.insert(key.clone(), checkpoint);
    while guard.len() > LIFECYCLE_CHECKPOINT_CAP {
        let Some(oldest) = guard
            .iter()
            .filter(|(k, _)| *k != &key)
            .min_by_key(|(_, entry)| entry.used)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        guard.remove(&oldest);
    }
}

fn read_prefix_samples(file: &File, prefix_len: u64) -> std::io::Result<(Vec<u8>, Vec<u8>)> {
    let sample_len = prefix_len.min(LIFECYCLE_CHECKPOINT_SAMPLE_BYTES as u64) as usize;
    let mut head = vec![0u8; sample_len];
    if sample_len > 0 {
        read_exact_at(file, &mut head, 0)?;
    }
    let mut tail = vec![0u8; sample_len];
    if sample_len > 0 {
        read_exact_at(file, &mut tail, prefix_len - sample_len as u64)?;
    }
    Ok((head, tail))
}

/// Fast byte-level prefilter used ONLY past the page window when looking solely for `lifecycle`
/// and/or Codex `usage`. Returns `false` only when the JSON line cannot match either target,
/// skipping `serde_json::from_str::<Value>` on multi-kilobyte tool-output rows.
fn extra_scan_bytes_may_match(
    bytes: &[u8],
    codex: bool,
    need_usage: bool,
    decode_lifecycle: Option<SessionChatLifecycleDecoder>,
    need_lifecycle: bool,
) -> bool {
    // Validate UTF-8 once per line so subsequent pattern checks use std's Two-Way `str::contains`
    // directly without re-scanning UTF-8 on every needle.
    let utf8 = std::str::from_utf8(bytes).ok();
    let contains = |needle: &str| -> bool {
        if needle.is_empty() || bytes.len() < needle.len() {
            return false;
        }
        match utf8 {
            Some(text) => text.contains(needle),
            None => bytes
                .windows(needle.len())
                .any(|window| window == needle.as_bytes()),
        }
    };
    if need_usage
        && [
            "token_count",
            "token_usage_record",
            "turn_context",
            "session_meta",
        ]
        .iter()
        .any(|needle| contains(needle))
    {
        return true;
    }
    if !need_lifecycle {
        return false;
    }
    let Some(decoder) = decode_lifecycle else {
        return false;
    };
    if codex
        || std::ptr::fn_addr_eq(
            decoder,
            decode_codex_turn_lifecycle as SessionChatLifecycleDecoder,
        )
    {
        return contains("event_msg");
    }
    if std::ptr::fn_addr_eq(
        decoder,
        decode_claude_turn_lifecycle as SessionChatLifecycleDecoder,
    ) {
        if contains("interrupted") {
            return true;
        }
        if contains("\"type\":\"progress\"")
            || contains("\"type\": \"progress\"")
            || contains("\"type\":\"file-history-snapshot\"")
            || contains("\"type\": \"file-history-snapshot\"")
        {
            return false;
        }
        if contains("\"type\":\"tool_result\"") || contains("\"type\": \"tool_result\"") {
            return false;
        }
        if contains("\"stop_reason\":\"tool_use\"")
            || contains("\"stop_reason\": \"tool_use\"")
            || contains("\"stop_reason\":null")
            || contains("\"stop_reason\": null")
        {
            return false;
        }
        return true;
    }
    if std::ptr::fn_addr_eq(
        decoder,
        decode_freebuff_turn_lifecycle as SessionChatLifecycleDecoder,
    ) || std::ptr::fn_addr_eq(
        decoder,
        decode_acp_turn_lifecycle as SessionChatLifecycleDecoder,
    ) || std::ptr::fn_addr_eq(
        decoder,
        decode_zcode_turn_lifecycle as SessionChatLifecycleDecoder,
    ) {
        return contains("lifecycle");
    }
    if std::ptr::fn_addr_eq(
        decoder,
        crate::session_chat_opencode::decode_lifecycle as SessionChatLifecycleDecoder,
    ) {
        return contains("opencodeLifecycle");
    }
    if std::ptr::fn_addr_eq(
        decoder,
        crate::session_chat_muse::decode_lifecycle as SessionChatLifecycleDecoder,
    ) {
        return contains("museLifecycle");
    }
    true
}

pub(crate) fn find_last_complete_line_end(file: &File, end: u64) -> std::io::Result<u64> {
    if end == 0 {
        return Ok(0);
    }
    let mut last = [0u8; 1];
    read_exact_at(file, &mut last, end - 1)?;
    if last[0] == b'\n' {
        return Ok(end);
    }
    let mut cursor = end - 1;
    let mut buffer = vec![0u8; TAIL_CHUNK_BYTES];
    while cursor > 0 {
        let start = cursor.saturating_sub(TAIL_CHUNK_BYTES as u64);
        let length = (cursor - start) as usize;
        read_exact_at(file, &mut buffer[..length], start)?;
        for index in (0..length).rev() {
            if buffer[index] == b'\n' {
                return Ok(start + index as u64 + 1);
            }
        }
        cursor = start;
    }
    Ok(0)
}

/// Reads the first line (up to and including `\n`, bounded by
/// `MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES`) from an already-open `file` using positional reads,
/// avoiding a second `File::open` syscall.
fn read_first_line(file: &File, file_size: u64) -> std::io::Result<String> {
    let max_bytes = file_size.min(MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES as u64);
    let mut out = Vec::new();
    let mut offset = 0u64;
    let mut buf = [0u8; 4096];
    while offset < max_bytes {
        let take = ((max_bytes - offset).min(buf.len() as u64)) as usize;
        read_exact_at(file, &mut buf[..take], offset)?;
        if let Some(nl) = buf[..take].iter().position(|&b| b == b'\n') {
            out.extend_from_slice(&buf[..=nl]);
            break;
        }
        out.extend_from_slice(&buf[..take]);
        offset += take as u64;
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

pub fn read_session_chat_transcript_tail_file(
    file_path: &Path,
    limit: usize,
    decode: SessionChatLineDecoder,
    include_trailing_line: bool,
    end_offset: Option<u64>,
    decode_lifecycle: Option<SessionChatLifecycleDecoder>,
    lineage: Option<SessionChatLineageExtractor>,
) -> std::io::Result<SessionChatTailFileResult> {
    let file = File::open(file_path)?;
    let file_size = file.metadata()?.len();
    let end = file_size.min(end_offset.unwrap_or(u64::MAX));
    if end == 0 {
        return Ok(SessionChatTailFileResult::default());
    }
    let consumed_to = if include_trailing_line {
        end
    } else {
        find_last_complete_line_end(&file, end)?
    };
    if consumed_to == 0 {
        return Ok(SessionChatTailFileResult::default());
    }

    let mut trailing = [0u8; 1];
    read_exact_at(&file, &mut trailing, consumed_to - 1)?;
    // A window that does not end on a newline means the first-decoded (newest)
    // record is a partial write — tolerate one malformed record silently.
    let mut ignore_next_malformed_record = trailing[0] != b'\n';
    let mut cursor = consumed_to - u64::from(trailing[0] == b'\n');

    /*
    CDXC:SessionChat 2026-09-02:
    Claude's tree needs the rows ABOVE this window to decide the fate of the
    rows inside it, so a paginated read starts from the boundary state the page
    above established (`session_chat_branch`). The live tail of the file has
    nothing above it and only consults the pending-rewind store.
    */
    let branch_enabled = lineage.is_some();
    let version = branch_enabled
        .then(|| read_transcript_file_version(file_path).ok())
        .flatten();
    let branch_decode = if claude_decoder_pictures(decode).is_some() {
        decode_claude_transcript_line as SessionChatLineDecoder
    } else {
        decode
    };
    let boundary = session_chat_branch_boundary(
        file_path,
        version.as_ref(),
        end_offset.map(|_| end),
        branch_decode,
    );
    let mut branch = ActiveBranchScan::new(file_path, branch_enabled, boundary);

    // Only Codex rollouts start with a `session_meta` header; skip the header read and JSON parse
    // completely for Claude and all other non-Codex transcripts, and reuse the already-open handle
    // for Codex so we never double-open the file.
    let may_be_codex = codex_decoder_pictures(decode).is_some();
    let mut codex_stats = crate::session_chat_codex_stats::CodexSessionStats::default();
    let codex_header_record: Option<Map<String, Value>> = if may_be_codex {
        let header = read_first_line(&file, file_size)?;
        match serde_json::from_str::<Value>(&header) {
            Ok(Value::Object(record))
                if record.get("type").and_then(Value::as_str) == Some("session_meta") =>
            {
                Some(record)
            }
            _ => None,
        }
    } else {
        None
    };
    let codex = codex_header_record.is_some();
    let found_usage = std::cell::Cell::new(false);
    let retracted = std::cell::Cell::new(false);
    let mut accumulator = TailLineAccumulator::new();
    let mut newest_first: Vec<(SessionChatMessage, u64)> = Vec::new();
    // Queue enqueue rows decode to temporary bubbles, but replay below removes
    // them once the matching release is in the window. Do not let those
    // provisional rows satisfy the page limit: doing so can stop the reverse
    // scan early, prune the released bubbles, and then incorrectly report that
    // the short page is the beginning of the transcript.
    let mut stable_message_count = 0usize;
    let mut lifecycle: Option<SessionChatTurnLifecycle> = None;
    let mut malformed_record_count = 0usize;
    let mut oversized_record_count = 0usize;

    // Newest-first; replayed in file order once the window is complete.
    let mut queue_ops: Vec<(u64, TranscriptQueueOp)> = Vec::new();

    // When a page cuts right between `compact_boundary` and `/compact`, scan one additional stable
    // row before `compact_boundary` so `TranscriptTimestampFloor` sees the pre-compaction time and
    // clamps a queued `/compact` consistently with a full or live read.
    let needs_pre_compaction_row = |stable: usize, rows: &[(SessionChatMessage, u64)]| -> bool {
        limit > 0
            && stable == limit + 1
            && rows
                .iter()
                .rev()
                .find(|(message, _)| !message.queued)
                .is_some_and(|(message, _)| is_compact_boundary_row(message))
    };

    let mut decode_line = |accumulator: &mut TailLineAccumulator,
                           line_offset: u64,
                           extra_scan_only: bool,
                           within_extra_budget: bool,
                           lifecycle_resolved: bool,
                           newest_first: &mut Vec<(SessionChatMessage, u64)>,
                           lifecycle: &mut Option<SessionChatTurnLifecycle>,
                           ignore_next_malformed_record: &mut bool,
                           malformed_record_count: &mut usize,
                           branch: &mut ActiveBranchScan,
                           queue_ops: &mut Vec<(u64, TranscriptQueueOp)>,
                           stable_message_count: &mut usize| {
        let Some(line) = accumulator.take_line() else {
            return;
        };
        if extra_scan_only
            && !extra_scan_bytes_may_match(
                line.as_bytes(),
                codex,
                within_extra_budget && codex && !found_usage.get(),
                decode_lifecycle,
                end_offset.is_none() && decode_lifecycle.is_some() && !lifecycle_resolved,
            )
        {
            return;
        }
        let Ok(parsed_value) = serde_json::from_str::<Value>(&line) else {
            if *ignore_next_malformed_record {
                *ignore_next_malformed_record = false;
                return;
            }
            *malformed_record_count += 1;
            return;
        };
        *ignore_next_malformed_record = false;
        let record = parsed_value.as_object();
        if may_be_codex {
            if let Some(record) = record {
                codex_stats.observe_record(record, true);
            }
            found_usage.set(codex_stats.context.is_some());
        }
        let fallback_id = transcript_fallback_id(file_path, line_offset);
        if lifecycle.is_none() {
            if let Some(decode_lifecycle) = decode_lifecycle {
                *lifecycle = match record {
                    Some(record) => {
                        decode_lifecycle_with_record(decode_lifecycle, &line, record, &fallback_id)
                    }
                    None => decode_lifecycle(&line, &fallback_id),
                };
            }
        }
        // A long tool burst can put the latest usage before the message page.
        // Continue looking for stats without retaining another page of messages.
        if extra_scan_only {
            return;
        }
        let decoded = match record {
            Some(record) => decode_line_with_record(decode, &line, record, &fallback_id),
            None => decode(&line, &fallback_id),
        };
        let row_lineage = lineage.and_then(|extract| match record {
            Some(record) => extract_lineage_with_record(extract, &line, record, &fallback_id),
            None => extract(&line, &fallback_id),
        });
        if let Some(row_lineage) = row_lineage {
            let verdict = branch.observe(line_offset, &row_lineage, decoded.as_ref());
            for key in row_lineage.delivered_queue_keys {
                queue_ops.push((line_offset, TranscriptQueueOp::Left { key: Some(key) }));
            }
            if row_lineage.queue.is_some() {
                if let Some(queue_op) = row_lineage.queue {
                    queue_ops.push((line_offset, queue_op));
                }
                if let Some(mut message) = decoded {
                    message.byte_offset = Some(line_offset);
                    if !message.queued {
                        *stable_message_count += 1;
                    }
                    newest_first.push((message, line_offset));
                }
                return;
            }
            match verdict {
                BranchVerdict::Keep => {}
                BranchVerdict::Drop => {
                    retracted.set(true);
                    return;
                }
                BranchVerdict::DropSubtree { offsets } => {
                    retracted.set(true);
                    // The retracted prompt's descendants were scanned before it
                    // was proven dead, so they are already in the window.
                    let dropped: HashSet<u64> = offsets.into_iter().collect();
                    newest_first.retain(|(message, offset)| {
                        if !dropped.contains(offset) {
                            return true;
                        }
                        if !message.queued {
                            *stable_message_count -= 1;
                        }
                        false
                    });
                    return;
                }
            }
        }
        if let Some(mut message) = decoded {
            message.byte_offset = Some(line_offset);
            if !message.queued {
                *stable_message_count += 1;
            }
            newest_first.push((message, line_offset));
        }
    };

    // CDXC:SessionChat 2026-12-27 WHY:
    // A working chat's file is looked at again after every few rows it gained, and each look read
    // 64 KB for them: 50 MB a minute with 40 working agents (issue #2587). The first piece is small
    // now, and a page that reaches further back soon reads the large ones.
    let mut piece = FIRST_TAIL_CHUNK_BYTES;
    let mut buffer = vec![0u8; TAIL_CHUNK_BYTES];
    // A page that stops the moment its limit is met cannot decide the fate of
    // the rows it is handing out, because the prompt that retracts a branch is
    // OLDER than the branch. `keep_scanning` holds the scan open while the
    // branch scanner is still waiting for a row it has to reach.
    let mut scanning = true;
    let mut extra_scan_start: Option<u64> = None;
    let mut extra_scan_lines: usize = 0;
    let mut lifecycle_resolved = false;
    let mut cached_checkpoint: Option<Option<LifecycleCheckpoint>> = None;
    let mut file_identity: Option<Option<String>> = version
        .as_ref()
        .map(|version| Some(version.identity.clone()));
    while cursor > 0 && scanning {
        crate::session_chat_one_read::keep_reading()?;
        let start = cursor.saturating_sub(piece as u64);
        piece = (piece * 2).min(TAIL_CHUNK_BYTES);
        let length = (cursor - start) as usize;
        read_exact_at(&file, &mut buffer[..length], start)?;
        let mut segment_end = length;
        let mut index = length;
        while index > 0 && scanning {
            index -= 1;
            if buffer[index] != b'\n' {
                continue;
            }
            let line_offset = start + index as u64 + 1;
            let extra_scan_only = stable_message_count > limit
                && !branch.keep_scanning(line_offset)
                && !needs_pre_compaction_row(stable_message_count, &newest_first);
            let slice = &buffer[index + 1..segment_end];
            if extra_scan_only {
                extra_scan_start.get_or_insert(line_offset);
                extra_scan_lines += 1;
            }
            let within_extra_budget = extra_scan_lines <= EXTRA_BACKWARD_SCAN_MAX_LINES
                && extra_scan_start.is_none_or(|started| {
                    started.saturating_sub(line_offset) < EXTRA_BACKWARD_SCAN_MAX_BYTES
                });
            let skip_single_part = extra_scan_only
                && accumulator.parts.is_empty()
                && !accumulator.oversized
                && !extra_scan_bytes_may_match(
                    slice,
                    codex,
                    within_extra_budget && codex && !found_usage.get(),
                    decode_lifecycle,
                    end_offset.is_none() && decode_lifecycle.is_some() && !lifecycle_resolved,
                );
            if !skip_single_part {
                accumulator.retain_part(slice, &mut oversized_record_count);
                if accumulator.oversized {
                    accumulator.reset();
                } else {
                    decode_line(
                        &mut accumulator,
                        line_offset,
                        extra_scan_only,
                        within_extra_budget,
                        lifecycle_resolved,
                        &mut newest_first,
                        &mut lifecycle,
                        &mut ignore_next_malformed_record,
                        &mut malformed_record_count,
                        &mut branch,
                        &mut queue_ops,
                        &mut stable_message_count,
                    );
                }
            }
            if lifecycle.is_some() {
                lifecycle_resolved = true;
            }
            let next_extra_scan_only = stable_message_count > limit
                && !branch.keep_scanning(line_offset)
                && !needs_pre_compaction_row(stable_message_count, &newest_first);
            if next_extra_scan_only && end_offset.is_none() && !lifecycle_resolved {
                if let Some(decoder) = decode_lifecycle {
                    let checkpoint_slot = cached_checkpoint
                        .get_or_insert_with(|| load_lifecycle_checkpoint(file_path, decoder));
                    if let Some(cp) = checkpoint_slot.as_ref() {
                        if cp.prefix_len > 0
                            && cp.prefix_len <= consumed_to
                            && line_offset <= cp.prefix_len
                        {
                            let identity = file_identity.get_or_insert_with(|| {
                                read_transcript_file_version(file_path)
                                    .ok()
                                    .map(|version| version.identity)
                            });
                            let matched = identity.as_deref() == Some(cp.identity.as_str())
                                && read_prefix_samples(&file, cp.prefix_len).ok().is_some_and(
                                    |(head, tail)| head == cp.head_sample && tail == cp.tail_sample,
                                );
                            if matched {
                                lifecycle = cp.lifecycle.clone();
                                lifecycle_resolved = true;
                            }
                            *checkpoint_slot = None;
                        }
                    }
                }
            }
            let continue_extra_budget = extra_scan_lines < EXTRA_BACKWARD_SCAN_MAX_LINES
                && extra_scan_start.is_none_or(|started| {
                    started.saturating_sub(line_offset) < EXTRA_BACKWARD_SCAN_MAX_BYTES
                });
            scanning = stable_message_count <= limit
                || needs_pre_compaction_row(stable_message_count, &newest_first)
                || branch.keep_scanning(line_offset)
                // A long tool burst can push a Codex usage record outside the visible page;
                // bound the usage-only extra scan by EXTRA_BACKWARD_SCAN_MAX_{BYTES,LINES}.
                || (continue_extra_budget && codex && end_offset.is_none() && !found_usage.get())
                // Active turn lifecycle (e.g. a long Claude turn with >1,000 tool rows after the
                // prompt) must never be dropped past the extra scan budget. Non-boundary rows skip
                // JSON parsing via `extra_scan_bytes_may_match`, and `LIFECYCLE_CHECKPOINTS` stops
                // repeated live reads at the previously scanned end.
                || (end_offset.is_none() && decode_lifecycle.is_some() && !lifecycle_resolved);
            segment_end = index;
        }
        if segment_end > 0 {
            accumulator.retain_part(&buffer[..segment_end], &mut oversized_record_count);
        }
        cursor = start;
    }
    if cursor == 0 && !accumulator.parts.is_empty() && scanning {
        let extra_scan_only = stable_message_count > limit
            && !branch.keep_scanning(0)
            && !needs_pre_compaction_row(stable_message_count, &newest_first);
        let within_extra_budget = extra_scan_lines < EXTRA_BACKWARD_SCAN_MAX_LINES
            && extra_scan_start.is_none_or(|started| started < EXTRA_BACKWARD_SCAN_MAX_BYTES);
        decode_line(
            &mut accumulator,
            0,
            extra_scan_only,
            within_extra_budget,
            lifecycle_resolved,
            &mut newest_first,
            &mut lifecycle,
            &mut ignore_next_malformed_record,
            &mut malformed_record_count,
            &mut branch,
            &mut queue_ops,
            &mut stable_message_count,
        );
    }

    drop(decode_line);
    if end_offset.is_none() && trailing[0] == b'\n' && consumed_to > 0 {
        if let Some(decoder) = decode_lifecycle {
            if extra_scan_start.is_some()
                || lifecycle.is_none()
                || lifecycle
                    .as_ref()
                    .is_some_and(|l| l.state == SessionChatTurnLifecycleState::Working)
            {
                let identity = file_identity.get_or_insert_with(|| {
                    read_transcript_file_version(file_path)
                        .ok()
                        .map(|version| version.identity)
                });
                if let (Some(identity), Ok((head_sample, tail_sample))) =
                    (identity.clone(), read_prefix_samples(&file, consumed_to))
                {
                    store_lifecycle_checkpoint(
                        file_path,
                        decoder,
                        LifecycleCheckpoint {
                            identity,
                            prefix_len: consumed_to,
                            head_sample,
                            tail_sample,
                            lifecycle: lifecycle.clone(),
                            used: Instant::now(),
                        },
                    );
                }
            }
        }
    }
    if let Some(record) = codex_header_record.as_ref() {
        codex_stats.observe_record(record, true);
    }
    newest_first.reverse();
    queue_ops.reverse();
    let outstanding = replay_transcript_queue(&queue_ops);
    let still_queued: HashSet<u64> = outstanding.iter().map(|(_, offset)| *offset).collect();
    let outstanding_queued_prompts: Vec<(String, String)> = outstanding
        .iter()
        .map(|(key, offset)| (key.clone(), transcript_fallback_id(file_path, *offset)))
        .collect();
    // A released entry's bubble is replaced by the row the harness wrote for
    // the delivery, so it must not survive in the window that carries both.
    newest_first.retain(|(message, offset)| !message.queued || still_queued.contains(offset));
    let mut timestamp_floor = TranscriptTimestampFloor::default();
    for (message, _) in newest_first.iter_mut() {
        timestamp_floor.stamp(message);
    }
    let chronological = newest_first;
    let selected: Vec<(SessionChatMessage, u64)> = if limit > 0 {
        // limit <= 0 must yield [] — a slice(-0) style bug would return EVERYTHING.
        let skip = chronological.len().saturating_sub(limit);
        chronological.iter().skip(skip).cloned().collect()
    } else {
        Vec::new()
    };
    let has_more = limit > 0 && chronological.len() > limit;
    let before_offset = selected.first().map(|(_, offset)| *offset).unwrap_or(end);
    // Joined after the page is cut, so a summary is never folded into a row outside the page.
    let mut messages: Vec<SessionChatMessage> =
        selected.into_iter().map(|(message, _)| message).collect();
    let mut codex_thoughts = None;
    if codex {
        let (joined, stretch) = crate::session_chat_codex_thoughts::join_codex_thoughts(messages);
        messages = joined;
        codex_thoughts = Some(stretch);
    }
    let settled = end_offset.is_none()
        && consumed_to == file_size
        && trailing[0] == b'\n'
        && !may_be_codex
        && !retracted.get()
        && !branch.has_cutoff();
    if let Some(version) = version.as_ref() {
        remember_session_chat_branch_boundary(
            file_path,
            version,
            before_offset,
            branch.boundary_at(before_offset),
        );
    }
    Ok(SessionChatTailFileResult {
        codex_stats,
        messages,
        lifecycle,
        consumed_to,
        has_more,
        before_offset,
        malformed_record_count,
        oversized_record_count,
        outstanding_queued_prompts,
        newest_tree_row_id: branch.newest_kept_row_id(),
        codex_thoughts,
        growth: settled
            .then(|| TailGrowth::at(&file, consumed_to, &timestamp_floor, branch.newest_row()))
            .flatten(),
        timestamp_floor,
    })
}

/// Replays queue bookkeeping rows in file order and returns what is still
/// waiting, oldest first, as `(normalized text, enqueue byte offset)`.
///
/// A removal whose text matches nothing is IGNORED rather than treated as a
/// FIFO pop: in a bounded window its enqueue is usually just off the top, and
/// popping would retract a prompt that is genuinely still queued.
fn replay_transcript_queue(ops: &[(u64, TranscriptQueueOp)]) -> Vec<(String, u64)> {
    let mut queue: VecDeque<(String, u64)> = VecDeque::new();
    for (offset, op) in ops {
        match op {
            TranscriptQueueOp::Enqueued { key } => queue.push_back((key.clone(), *offset)),
            TranscriptQueueOp::Left { key: Some(key) } => {
                if let Some(index) = queue.iter().position(|(queued, _)| queued == key) {
                    queue.remove(index);
                }
            }
            TranscriptQueueOp::Left { key: None } => {
                queue.pop_front();
            }
            TranscriptQueueOp::Cleared => queue.clear(),
        }
    }
    queue.into_iter().collect()
}

struct PiTranscriptTreeEntry {
    id: String,
    parent_id: Option<String>,
    record: Map<String, Value>,
    offset: u64,
}

/*
Pi-family session files are append-only trees. The final entry is the current
leaf; chat history is the root-to-leaf ancestry, not every line ever appended
to the file. Read the tree once, then apply the same tail/pagination contract
as the linear transcript reader to the decoded active branch.
*/
pub(crate) fn read_pi_session_chat_transcript_tail_file_with_pictures(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    include_trailing_line: bool,
    end_offset: Option<u64>,
    pictures: DecodePictures,
) -> std::io::Result<SessionChatTailFileResult> {
    let file = File::open(file_path)?;
    let file_size = file.metadata()?.len();
    if file_size == 0 {
        return Ok(SessionChatTailFileResult::default());
    }
    let selection_end = file_size.min(end_offset.unwrap_or(u64::MAX));
    let mut reader = BufReader::new(file.take(file_size));
    let mut entries = Vec::new();
    let mut offset = 0u64;
    let mut consumed_to = 0u64;
    let mut malformed_record_count = 0usize;
    let mut oversized_record_count = 0usize;
    loop {
        crate::session_chat_one_read::keep_reading()?;
        let line_offset = offset;
        let mut bytes = Vec::new();
        let read = reader.read_until(b'\n', &mut bytes)?;
        if read == 0 {
            break;
        }
        offset += read as u64;
        let newline_terminated = bytes.last() == Some(&b'\n');
        if !newline_terminated && !include_trailing_line {
            break;
        }
        consumed_to = offset;
        if bytes.len() > MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES {
            oversized_record_count += 1;
            continue;
        }
        if newline_terminated {
            bytes.pop();
            if bytes.last() == Some(&b'\r') {
                bytes.pop();
            }
        }
        if bytes.is_empty() {
            continue;
        }
        let line = String::from_utf8_lossy(&bytes).into_owned();
        let Some(Value::Object(record)) = serde_json::from_str::<Value>(&line).ok() else {
            malformed_record_count += 1;
            continue;
        };
        let Some(id) = extract_string(record.get("id")) else {
            continue;
        };
        entries.push(PiTranscriptTreeEntry {
            id,
            parent_id: extract_string(record.get("parentId")),
            record,
            offset: line_offset,
        });
    }

    let newest_leaf_id = entries.last().map(|entry| entry.id.clone());
    let by_id = entries
        .iter()
        .map(|entry| (entry.id.as_str(), entry))
        .collect::<std::collections::HashMap<_, _>>();
    let mut active_ids = HashSet::new();
    let mut cursor = entries.last().map(|entry| entry.id.as_str());
    for _ in 0..=entries.len() {
        let Some(id) = cursor else {
            break;
        };
        if !active_ids.insert(id.to_string()) {
            break;
        }
        cursor = by_id.get(id).and_then(|entry| entry.parent_id.as_deref());
    }

    // Command Code writes the same tree with its own content blocks (session_chat_decode_commandcode.rs).
    let (decode_entry, decode_lifecycle): (
        fn(&Map<String, Value>, &str, DecodePictures) -> Vec<SessionChatMessage>,
        fn(&Map<String, Value>, &str) -> Option<SessionChatTurnLifecycle>,
    ) = if agent == SessionChatTranscriptAgent::CommandCode {
        (
            decode_commandcode_transcript_entry_record_with_pictures,
            decode_commandcode_turn_lifecycle_record,
        )
    } else {
        (
            decode_pi_transcript_entry_record_with_pictures,
            decode_pi_turn_lifecycle_record,
        )
    };
    let mut chronological = Vec::new();
    // The newest turn boundary on the active branch (`decode_pi_turn_lifecycle_record`).
    let mut lifecycle = None;
    for entry in entries {
        if entry.offset >= selection_end || !active_ids.contains(&entry.id) {
            continue;
        }
        let fallback_id = transcript_fallback_id(file_path, entry.offset);
        if let Some(next) = decode_lifecycle(&entry.record, &fallback_id) {
            lifecycle = Some(next);
        }
        for mut message in decode_entry(&entry.record, &fallback_id, pictures) {
            message.byte_offset = Some(entry.offset);
            chronological.push((message, entry.offset));
        }
    }
    let local_slash = if agent == SessionChatTranscriptAgent::Pi {
        crate::session_chat_omp_local::read_local_slash_messages(file_path)
    } else {
        Vec::new()
    };
    if !local_slash.is_empty() {
        let max_real_ts = chronological
            .iter()
            .filter_map(|(msg, _)| msg.timestamp)
            .max();
        let include_all = end_offset.is_none();
        let mut tagged: Vec<(i64, u8, usize, SessionChatMessage, u64)> =
            Vec::with_capacity(chronological.len() + local_slash.len());
        let mut last_ts = 0i64;
        for (idx, (msg, off)) in chronological.into_iter().enumerate() {
            let ts = msg.timestamp.unwrap_or(last_ts);
            last_ts = ts;
            tagged.push((ts, 0, idx, msg, off));
        }
        for (idx, mut msg) in local_slash.into_iter().enumerate() {
            let ts = msg.timestamp.unwrap_or(i64::MAX);
            if !include_all && max_real_ts.is_some_and(|cap| ts > cap) {
                continue;
            }
            let anchor_offset = tagged
                .iter()
                .filter(|(rts, kind, _, _, _)| *kind == 0 && *rts <= ts)
                .map(|(_, _, _, _, off)| *off)
                .last()
                .unwrap_or(0);
            msg.byte_offset = Some(anchor_offset);
            tagged.push((ts, 1, idx, msg, anchor_offset));
        }
        tagged.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        chronological = tagged
            .into_iter()
            .map(|(_, _, _, msg, off)| (msg, off))
            .collect();
    }
    let selected: Vec<(SessionChatMessage, u64)> = if limit > 0 {
        let mut skip = chronological.len().saturating_sub(limit);
        // One entry can decode to several rows (thinking, then the reply) at one offset. An older
        // page ends before `before_offset`, so a page never starts in the middle of an entry.
        while skip > 0 && chronological[skip - 1].1 == chronological[skip].1 {
            skip -= 1;
        }
        chronological.iter().skip(skip).cloned().collect()
    } else {
        Vec::new()
    };
    let has_more = limit > 0 && chronological.len() > selected.len();
    let before_offset = selected
        .first()
        .map(|(_, offset)| *offset)
        .unwrap_or(selection_end);
    let messages: Vec<SessionChatMessage> =
        selected.into_iter().map(|(message, _)| message).collect();
    let mut timestamp_floor = TranscriptTimestampFloor::default();
    timestamp_floor.seed(messages.iter().rev().find_map(|message| message.timestamp));
    Ok(SessionChatTailFileResult {
        codex_stats: Default::default(),
        messages,
        lifecycle,
        consumed_to,
        has_more,
        before_offset,
        malformed_record_count,
        oversized_record_count,
        // Pi has no prompt queue.
        outstanding_queued_prompts: Vec::new(),
        // Leaf id of the Pi/Command Code tree, used by `drain.rs` to verify linear appends
        // without re-reading the entire file from byte 0.
        newest_tree_row_id: newest_leaf_id,
        codex_thoughts: None,
        growth: None,
        timestamp_floor,
    })
}

#[allow(clippy::too_many_arguments)]
fn read_session_chat_transcript_tail_file_for_agent(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    decode: SessionChatLineDecoder,
    include_trailing_line: bool,
    end_offset: Option<u64>,
    decode_lifecycle: Option<SessionChatLifecycleDecoder>,
    pictures: DecodePictures,
) -> std::io::Result<SessionChatTailFileResult> {
    if matches!(
        agent,
        SessionChatTranscriptAgent::Pi | SessionChatTranscriptAgent::CommandCode
    ) {
        read_pi_session_chat_transcript_tail_file_with_pictures(
            agent,
            file_path,
            limit,
            include_trailing_line,
            end_offset,
            pictures,
        )
    } else {
        read_session_chat_transcript_tail_file(
            file_path,
            limit,
            decode,
            include_trailing_line,
            end_offset,
            decode_lifecycle,
            session_chat_lineage_extractor(agent),
        )
    }
}

/// Pagination wrapper (upstream chat spec §4). `include_trailing_line = true` so a live
/// read can decode a torn final line's completed predecessors.
#[derive(Clone, Debug)]
pub enum SessionChatTailPage {
    NotFound,
    Page {
        codex_stats: Option<Value>,
        messages: Vec<SessionChatMessage>,
        /// Omitted on older pagination pages — they must never rewind the live lifecycle.
        lifecycle: Option<SessionChatTurnLifecycle>,
        has_more: bool,
        before_offset: u64,
    },
}

/// Answered from the last read of the same rows while the file is unchanged
/// (session_chat_tail_cache.rs, GitHub #668). Returns an `Arc` so cache hits never deep-clone
/// the page's messages. Skips saving inline transcript pictures.
#[track_caller]
pub fn read_session_chat_tail_page(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
) -> std::io::Result<Arc<SessionChatTailPage>> {
    read_session_chat_tail_page_with_pictures(
        agent,
        file_path,
        limit,
        before_offset,
        DecodePictures::Skip,
    )
}

/// [`read_session_chat_tail_page`] without asking OpenCode's service over HTTP: reads only the
/// mirror file already on disk. For callers under coordinator locks or on the supervisor tick
/// whose background refresher keeps the mirror files current.
#[track_caller]
pub fn read_session_chat_tail_page_local(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
) -> std::io::Result<Arc<SessionChatTailPage>> {
    read_session_chat_tail_page_inner(
        agent,
        file_path,
        limit,
        before_offset,
        DecodePictures::Skip,
        false,
    )
}

/// [`read_session_chat_tail_page`] with explicit picture handling (`DecodePictures::Save` for
/// opened chats, `DecodePictures::ExistingOnly` for read-only path checks).
#[track_caller]
pub fn read_session_chat_tail_page_with_pictures(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    pictures: DecodePictures,
) -> std::io::Result<Arc<SessionChatTailPage>> {
    read_session_chat_tail_page_inner(agent, file_path, limit, before_offset, pictures, true)
}

#[track_caller]
fn read_session_chat_tail_page_inner(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    pictures: DecodePictures,
    refresh_opencode: bool,
) -> std::io::Result<Arc<SessionChatTailPage>> {
    if refresh_opencode && agent == SessionChatTranscriptAgent::OpenCode && before_offset.is_none()
    {
        crate::session_chat_opencode::refresh_for_path(file_path);
    }
    crate::session_chat_tail_cache::tail_page(
        agent,
        file_path,
        limit,
        before_offset,
        pictures,
        std::panic::Location::caller(),
        || read_session_chat_tail_page_uncached(agent, file_path, limit, before_offset, pictures),
    )
}

fn read_session_chat_tail_page_uncached(
    agent: SessionChatTranscriptAgent,
    file_path: &Path,
    limit: usize,
    before_offset: Option<u64>,
    pictures: DecodePictures,
) -> std::io::Result<(SessionChatTailPage, Option<TailGrowth>)> {
    let decode = session_chat_line_decoder_with_pictures(agent, pictures);
    let decode_lifecycle = session_chat_lifecycle_decoder(agent);
    match read_session_chat_transcript_tail_file_for_agent(
        agent,
        file_path,
        limit,
        decode,
        true,
        before_offset,
        decode_lifecycle,
        pictures,
    ) {
        Ok(mut result) => Ok((
            SessionChatTailPage::Page {
                codex_stats: if before_offset.is_none() {
                    let mut options = None;
                    result.codex_stats.apply(&mut options);
                    options.map(|options| options.to_value())
                } else {
                    None
                },
                messages: result.messages,
                lifecycle: if before_offset.is_none() {
                    result.lifecycle
                } else {
                    None
                },
                has_more: result.has_more,
                before_offset: result.before_offset,
            },
            result.growth.take(),
        )),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok((SessionChatTailPage::NotFound, None))
        }
        Err(error) => Err(error),
    }
}

// ---------------------------------------------------------------------------
// Forward incremental reader (upstream chat spec §5.11)
// ---------------------------------------------------------------------------
