//! What a finished turn's work fold says while it is closed, and what each tool row reports on its
//! right: the counts beside "Worked for 2m 5s", every call's duration, and a failed call's reason.
//!
//! CDXC:SessionChat 2026-10-18 DECISION: User picked the "proposed" work and reply look (docs/2026-10-10/chat-cards-questions/06-work.html): "Worked for 2m 5s" carries its counts beside it (tool calls, files; the failure chip was dropped 2026-10-12, see `work_stats`) so the closed fold still tells the story; tool rows get a check or cross and their duration on the right, and a failed call is tinted and says what failed. The same day the user took back the design's labelled reply toolbar (Copy · Annotate · Save): a reply's actions stay the icon-only buttons shown on hover. The GPUI chat (`completed_work_row.rs`, `tool_run.rs`) and the phone (`TranscriptItemRow.tsx`, `ToolRows.tsx`) draw what this file decides. User (2026-10-18): "Say Worked for 12s not Worked 12s. this is in all places we mention how long we worked please", superseding the design's "Worked 2m 5s" wording (`turns::worked_duration_label`).

use crate::state::ChatRow;
use std::collections::HashMap;

use ghostex_gx_protocol::{ChatBlock, ChatMessage};
use serde_json::{json, Value};

use crate::transcript::background_rows::background_task_source;
use crate::transcript::jsstr::js_trim;
use crate::transcript::tool_fold::{pair_tool_blocks, split_blocks};
use crate::transcript::tool_rows::is_command_tool;
use crate::transcript::tool_summary::truncate_tool_preview;

/// How long a failed call's reason may run beside its preview.
const FAILURE_NOTE_LENGTH: usize = 60;

/// How far past a message the scan for its calls' results looks before it gives up.
const RESULT_SCAN_LIMIT: usize = 400;

/// "0.1s", "14.3s", "2m 5s", "1h 4m": how long one call ran.
pub fn tool_duration_label(ms: i64) -> String {
    if ms < 60_000 {
        return format!("{:.1}s", ms as f64 / 1000.0);
    }
    let seconds = (ms as f64 / 1000.0).round() as i64;
    if seconds < 3600 {
        let (minutes, rest) = (seconds / 60, seconds % 60);
        return if rest > 0 {
            format!("{minutes}m {rest}s")
        } else {
            format!("{minutes}m")
        };
    }
    let (hours, minutes) = (seconds / 3600, (seconds % 3600) / 60);
    if minutes > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{hours}h")
    }
}

/// How long each of `message`'s calls ran, by call id: from the row that recorded the call to the
/// row that recorded its result.
///
/// The transcript folds a run of tool-only rows into the message before them, so the merged
/// message's blocks no longer say when each was written; the times come from the rows as they
/// arrived, in `timeline` (the session's messages, or a deferred turn's rows). A call whose agent
/// records no call id, or whose result is not in yet, has no duration.
pub fn tool_durations<'a>(
    message: &ChatMessage,
    timelines: impl IntoIterator<Item = &'a [ChatRow]>,
) -> HashMap<String, i64> {
    tool_spans(message, timelines)
        .into_iter()
        .filter_map(|(id, (called, answered))| {
            let ms = answered - called;
            // Two rows stamped with the same instant say nothing about how long the call ran.
            (ms > 0).then_some((id, ms))
        })
        .collect()
}

/// When each of `message`'s answered calls started and ended, by call id, in epoch milliseconds:
/// [`tool_durations`]' reading, kept as the two ends so a tool-call card can time its whole burst
/// (`tool_card.rs`).
pub fn tool_spans<'a>(
    message: &ChatMessage,
    timelines: impl IntoIterator<Item = &'a [ChatRow]>,
) -> HashMap<String, (i64, i64)> {
    tool_times(message, timelines)
        .into_iter()
        .filter_map(|(id, (called, answered))| Some((id, (called, answered?))))
        .collect()
}

/// When each of `message`'s calls that has no result yet started, by call id, in epoch
/// milliseconds: what a running call's line counts up from (`tool_card.rs`).
pub fn tool_starts<'a>(
    message: &ChatMessage,
    timelines: impl IntoIterator<Item = &'a [ChatRow]>,
) -> HashMap<String, i64> {
    tool_times(message, timelines)
        .into_iter()
        .filter_map(|(id, (called, answered))| answered.is_none().then_some((id, called)))
        .collect()
}

/// How many rows past `start` a direct slice scan inspects before materializing the full
/// `call_id` timing maps. Normal tool pairs sit 0–2 rows apart, so scanning a tiny slice avoids
/// building two large `HashMap`s on every backfill batch while long tool bursts or unanswered
/// calls still drop from O(N * RESULT_SCAN_LIMIT) to O(N).
const DIRECT_SCAN_BUDGET: usize = 16;

/// One or more `(timeline_index, row_position, timestamp)` occurrences of a `call_id`.
/// Almost every call id is unique per timeline, so `One` avoids a `Vec` allocation in the common case.
#[derive(Debug)]
enum TimeSlots {
    One((u32, u32, i64)),
    Many(Vec<(u32, u32, i64)>),
}

impl TimeSlots {
    #[inline]
    fn push(&mut self, entry: (u32, u32, i64)) {
        match self {
            Self::One(first) => {
                let first = *first;
                *self = Self::Many(vec![first, entry]);
            }
            Self::Many(list) => list.push(entry),
        }
    }

    #[inline]
    fn first_in_window(&self, tl: u32, start: u32, end: u32) -> Option<i64> {
        match self {
            Self::One((t, pos, ts)) => (*t == tl && *pos >= start && *pos < end).then_some(*ts),
            Self::Many(list) => list
                .iter()
                .find(|(t, pos, _)| *t == tl && *pos >= start && *pos < end)
                .map(|(_, _, ts)| *ts),
        }
    }
}

/// Lazily built `call_id` -> timestamp maps for long tool bursts / unanswered calls.
#[derive(Debug, Default)]
struct CallTimingIndex<'a> {
    call_times: HashMap<&'a str, TimeSlots>,
    result_times: HashMap<&'a str, TimeSlots>,
}

impl<'a> CallTimingIndex<'a> {
    fn build(timelines: &[&'a [ChatRow]]) -> Self {
        let mut call_times: HashMap<&'a str, TimeSlots> = HashMap::new();
        let mut result_times: HashMap<&'a str, TimeSlots> = HashMap::new();
        for (tl_idx, timeline) in timelines.iter().enumerate() {
            let tl = tl_idx as u32;
            for (pos, row) in timeline.iter().enumerate() {
                let Some(ts) = row.timestamp else {
                    continue;
                };
                let pos_u32 = pos as u32;
                for block in &row.blocks {
                    match block {
                        ChatBlock::ToolCall {
                            call_id: Some(id), ..
                        } => {
                            call_times
                                .entry(id.as_str())
                                .and_modify(|slots| slots.push((tl, pos_u32, ts)))
                                .or_insert(TimeSlots::One((tl, pos_u32, ts)));
                        }
                        ChatBlock::ToolResult {
                            call_id: Some(id), ..
                        } => {
                            result_times
                                .entry(id.as_str())
                                .and_modify(|slots| slots.push((tl, pos_u32, ts)))
                                .or_insert(TimeSlots::One((tl, pos_u32, ts)));
                        }
                        _ => {}
                    }
                }
            }
        }
        Self {
            call_times,
            result_times,
        }
    }
}

/// Pre-built per-pass index over `[scope.messages]` (timeline 0) and any loaded deferred timelines
/// (`1..`), replacing per-message O(N) scans in [`tool_times`] and `image_blocks` with O(1) lookups.
///
/// Built in two tiers so small backfill batches pay only for `row_positions` (touching only
/// `row.id`), while tool bursts / unanswered calls and split `ImageRef`s lazily materialize the
/// `call_id` maps at most once per pass.
#[derive(Debug)]
pub struct TimelineIndex<'a> {
    timelines: Vec<&'a [ChatRow]>,
    /// First `(timeline_idx, row_pos)` where each row id appears across all timelines.
    /// Because timeline 0 is indexed first, `tl == 0` also identifies the first position in
    /// `scope.messages` alone.
    row_positions: HashMap<&'a str, (u32, u32)>,
    /// Lazily populated only when a message needs to scan past [`DIRECT_SCAN_BUDGET`] rows.
    call_timings: std::cell::OnceCell<CallTimingIndex<'a>>,
    /// Lazily populated only when `image_blocks` needs a cross-row `ToolCall` lookup.
    first_tool_call: std::cell::OnceCell<HashMap<&'a str, (&'a str, &'a Value)>>,
}

impl<'a> TimelineIndex<'a> {
    pub fn build(
        messages: &'a [ChatRow],
        deferred: impl IntoIterator<Item = &'a [ChatRow]>,
    ) -> Self {
        let timelines: Vec<&'a [ChatRow]> = std::iter::once(messages).chain(deferred).collect();
        let total_rows: usize = timelines.iter().map(|tl| tl.len()).sum();
        let mut row_positions: HashMap<&'a str, (u32, u32)> = HashMap::with_capacity(total_rows);
        for (tl_idx, timeline) in timelines.iter().enumerate() {
            let tl = tl_idx as u32;
            for (pos, row) in timeline.iter().enumerate() {
                row_positions
                    .entry(row.id.as_str())
                    .or_insert((tl, pos as u32));
            }
        }
        Self {
            timelines,
            row_positions,
            call_timings: std::cell::OnceCell::new(),
            first_tool_call: std::cell::OnceCell::new(),
        }
    }

    /// First `ToolCall { name, input }` matching `call_id` in timeline 0 (`scope.messages`).
    #[inline]
    pub fn first_tool_call(&self, call_id: &str) -> Option<(&'a str, &'a Value)> {
        let map = self.first_tool_call.get_or_init(|| {
            let mut map: HashMap<&'a str, (&'a str, &'a Value)> = HashMap::new();
            if let Some(messages) = self.timelines.first() {
                for row in *messages {
                    for block in &row.blocks {
                        if let ChatBlock::ToolCall {
                            name,
                            input,
                            call_id: Some(id),
                        } = block
                        {
                            map.entry(id.as_str()).or_insert((name.as_str(), input));
                        }
                    }
                }
            }
            map
        });
        map.get(call_id).copied()
    }

    /// [`tool_times`] answered without linear `position()` scans. Uses a bounded direct slice scan
    /// when every result sits within [`DIRECT_SCAN_BUDGET`] rows (0 extra map builds), and falls
    /// back to the lazily-built `CallTimingIndex` for long tool bursts / unanswered calls.
    pub fn tool_times(
        &self,
        message: &ChatMessage,
        main_only: bool,
    ) -> HashMap<String, (i64, Option<i64>)> {
        let mut wanted: HashMap<&str, (Option<i64>, Option<i64>)> = HashMap::new();
        for block in &message.blocks {
            if let ChatBlock::ToolCall {
                call_id: Some(id), ..
            } = block
            {
                wanted.entry(id.as_str()).or_default();
            }
        }
        if wanted.is_empty() {
            return HashMap::new();
        }
        let location = self
            .row_positions
            .get(message.id.as_str())
            .copied()
            .filter(|(tl, _)| !main_only || *tl == 0);
        if let Some((tl, start)) = location {
            if let Some(timings) = self.call_timings.get() {
                let end = start.saturating_add(RESULT_SCAN_LIMIT as u32);
                for (id, times) in wanted.iter_mut() {
                    times.0 = timings
                        .call_times
                        .get(*id)
                        .and_then(|slots| slots.first_in_window(tl, start, end));
                    times.1 = timings
                        .result_times
                        .get(*id)
                        .and_then(|slots| slots.first_in_window(tl, start, end));
                }
            } else {
                let timeline = self.timelines[tl as usize];
                let start_idx = start as usize;
                let window =
                    &timeline[start_idx..timeline.len().min(start_idx + RESULT_SCAN_LIMIT)];
                let direct_len = window.len().min(DIRECT_SCAN_BUDGET);
                let mut open = wanted.len();
                for row in &window[..direct_len] {
                    for block in &row.blocks {
                        match block {
                            ChatBlock::ToolCall {
                                call_id: Some(id), ..
                            } => {
                                if let Some(times) = wanted.get_mut(id.as_str()) {
                                    times.0 = times.0.or(row.timestamp);
                                }
                            }
                            ChatBlock::ToolResult {
                                call_id: Some(id), ..
                            } => {
                                if let Some(times) = wanted.get_mut(id.as_str()) {
                                    if times.1.is_none() && row.timestamp.is_some() {
                                        times.1 = row.timestamp;
                                        open -= 1;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if open == 0 {
                        break;
                    }
                }
                if open > 0 && window.len() > direct_len {
                    let timings = self
                        .call_timings
                        .get_or_init(|| CallTimingIndex::build(&self.timelines));
                    let end = start.saturating_add(RESULT_SCAN_LIMIT as u32);
                    for (id, times) in wanted.iter_mut() {
                        if times.0.is_none() {
                            times.0 = timings
                                .call_times
                                .get(*id)
                                .and_then(|slots| slots.first_in_window(tl, start, end));
                        }
                        if times.1.is_none() {
                            times.1 = timings
                                .result_times
                                .get(*id)
                                .and_then(|slots| slots.first_in_window(tl, start, end));
                        }
                    }
                }
            }
        }
        wanted
            .into_iter()
            .filter_map(|(id, (called, answered))| {
                let called = called.or(message.timestamp)?;
                Some((id.to_string(), (called, answered)))
            })
            .collect()
    }

    pub fn tool_spans(&self, message: &ChatMessage) -> HashMap<String, (i64, i64)> {
        self.tool_times(message, false)
            .into_iter()
            .filter_map(|(id, (called, answered))| Some((id, (called, answered?))))
            .collect()
    }

    pub fn tool_starts_in_main(&self, message: &ChatMessage) -> HashMap<String, i64> {
        self.tool_times(message, true)
            .into_iter()
            .filter_map(|(id, (called, answered))| answered.is_none().then_some((id, called)))
            .collect()
    }
}

/// Whether `message` carries at least one `ToolCall` with a `call_id`.
#[inline]
pub fn has_identified_tool_call(message: &ChatMessage) -> bool {
    message.blocks.iter().any(|block| {
        matches!(
            block,
            ChatBlock::ToolCall {
                call_id: Some(_),
                ..
            }
        )
    })
}

/// When each of `message`'s calls started and, once answered, ended: [`tool_spans`] and
/// [`tool_starts`] read the same scan. A call with no known start is left out.
pub(crate) fn tool_times<'a>(
    message: &ChatMessage,
    timelines: impl IntoIterator<Item = &'a [ChatRow]>,
) -> HashMap<String, (i64, Option<i64>)> {
    let mut wanted: HashMap<&str, (Option<i64>, Option<i64>)> = HashMap::new();
    for block in &message.blocks {
        if let ChatBlock::ToolCall {
            call_id: Some(id), ..
        } = block
        {
            wanted.entry(id.as_str()).or_default();
        }
    }
    if wanted.is_empty() {
        return HashMap::new();
    }
    for timeline in timelines {
        let Some(start) = timeline.iter().position(|row| row.id == message.id) else {
            continue;
        };
        let mut open = wanted.len();
        for row in timeline[start..].iter().take(RESULT_SCAN_LIMIT) {
            for block in &row.blocks {
                match block {
                    ChatBlock::ToolCall {
                        call_id: Some(id), ..
                    } => {
                        if let Some(times) = wanted.get_mut(id.as_str()) {
                            times.0 = times.0.or(row.timestamp);
                        }
                    }
                    ChatBlock::ToolResult {
                        call_id: Some(id), ..
                    } => {
                        if let Some(times) = wanted.get_mut(id.as_str()) {
                            if times.1.is_none() && row.timestamp.is_some() {
                                times.1 = row.timestamp;
                                open -= 1;
                            }
                        }
                    }
                    _ => {}
                }
            }
            if open == 0 {
                break;
            }
        }
        break;
    }
    wanted
        .into_iter()
        .filter_map(|(id, (called, answered))| {
            let called = called.or(message.timestamp)?;
            Some((id.to_string(), (called, answered)))
        })
        .collect()
}

/// "30ms", "1.2s", "41s", "1m 4s": a call's time on a tool-call card (`tool_card.rs`), shorter than
/// [`tool_duration_label`] because it sits beside the call's result.
pub fn tool_time_label(ms: i64) -> String {
    if ms < 1000 {
        return format!("{}ms", ms.max(1));
    }
    if ms < 10_000 {
        return format!("{:.1}s", ms as f64 / 1000.0);
    }
    if ms < 60_000 {
        return format!("{}s", (ms as f64 / 1000.0).round() as i64);
    }
    tool_duration_label(ms)
}

/// What a failed call's row says after its preview: the first line of what the tool reported,
/// without the harness's own error wrapper.
///
/// CDXC:SessionChat 2026-10-26 DECISION: User, about a failed Bash row that read "Exit code 1" after its red title: "please don't show 'Exit code 1' here for this kind of element in our chat transcript". Claude Code reports a failed command as "Exit code <n>" followed by the output; the row's red title and cross already say it failed, so a command call says nothing after its title (the next line of output does not take its place) and the exit code stays in the expanded row's output. Other tools' reasons are unchanged. A background command's own "exit code" reason (`background_rows.rs`) is a different row and keeps it.
pub fn failure_note(tool_name: Option<&str>, output: &str) -> String {
    let line = output
        .lines()
        .map(|line| {
            js_trim(
                line.trim_start_matches("<tool_use_error>")
                    .trim_end_matches("</tool_use_error>"),
            )
        })
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    if tool_name.is_some_and(is_command_tool) && is_exit_code_line(line) {
        return String::new();
    }
    truncate_tool_preview(line, FAILURE_NOTE_LENGTH)
}

/// "Exit code 1": the whole line Claude Code's Bash tool opens a failed result with.
fn is_exit_code_line(line: &str) -> bool {
    line.strip_prefix("Exit code ").is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The counts beside a finished turn's "Worked for 2m 5s": its tool calls and the files it changed.
///
/// CDXC:SessionChat 2026-10-12 DECISION: User: "no need to show "Failed" here" (the "1 failed" chip beside "Worked 5m 19s"). The fold counts only tool calls and files; a failed call still shows its cross and reason on its own row once the fold is opened. Supersedes the 2026-10-11 design's failure chip ("a failure that was fixed").
///
/// Each entry is `{kind, label}`; `kind` is `tools` or `files`, which the renderers turn into the
/// chip's glyph. A turn whose rows are still on the server (`deferredWork`) knows only its files
/// until it is opened.
pub fn work_stats(rows: &[&ChatMessage], changed_files: usize) -> Vec<Value> {
    counted_work_stats(tool_call_count(rows), changed_files)
}

/// The tool calls [`work_stats`] counts in `rows`.
pub fn tool_call_count(rows: &[&ChatMessage]) -> usize {
    rows.iter()
        .map(|message| {
            // A background task's end counts as the call it reports (`background_rows.rs`).
            let message = background_task_source(message);
            let (_, tools) = split_blocks(&message.blocks);
            pair_tool_blocks(tools)
                .iter()
                .filter(|pair| pair.call_name().is_some() && pair.call_input().is_some())
                .count()
        })
        .sum()
}

/// The calls of [`tool_call_count`] that sent another agent a message (`ghostex agents send`,
/// `coordinator start-thread`, Claude's `SendMessage`), which draw a "Message to …" card.
pub fn sent_call_count(rows: &[&ChatMessage]) -> usize {
    rows.iter()
        .map(|message| {
            let message = background_task_source(message);
            let (_, tools) = split_blocks(&message.blocks);
            pair_tool_blocks(tools)
                .iter()
                .filter(|pair| pair.call_name().is_some() && pair.call_input().is_some())
                .filter(|pair| {
                    !crate::transcript::sent_message::sent_agent_messages(pair, &[]).is_empty()
                })
                .count()
        })
        .sum()
}

/// [`work_stats`] for counts already taken: a Reduced line adds up its turns'
/// (`grouped_work.rs`).
pub fn counted_work_stats(calls: usize, changed_files: usize) -> Vec<Value> {
    let mut stats = Vec::new();
    if calls > 0 {
        stats.push(json!({
            "kind": "tools",
            "label": format!("{calls} tool {}", if calls == 1 { "call" } else { "calls" }),
        }));
    }
    if changed_files > 0 {
        stats.push(json!({
            "kind": "files",
            "label": format!("{changed_files} {}", if changed_files == 1 { "file" } else { "files" }),
        }));
    }
    stats
}

#[cfg(test)]
mod failure_note_tests {
    use super::failure_note;

    #[test]
    fn a_failed_bash_result_shows_no_exit_code_line() {
        assert_eq!(
            failure_note(Some("Bash"), "Exit code 1\nboom: not found"),
            ""
        );
        assert_eq!(failure_note(Some("Bash"), "Exit code 127"), "");
    }

    #[test]
    fn a_bash_failure_that_says_something_else_keeps_it() {
        assert_eq!(
            failure_note(Some("Bash"), "command not found: foo"),
            "command not found: foo"
        );
    }

    #[test]
    fn a_non_command_failure_keeps_its_summary() {
        assert_eq!(
            failure_note(Some("Read"), "Exit code 1\nboom"),
            "Exit code 1"
        );
        assert_eq!(
            failure_note(
                Some("Read"),
                "<tool_use_error>File does not exist.</tool_use_error>"
            ),
            "File does not exist."
        );
    }

    #[test]
    fn a_background_commands_reason_is_unchanged() {
        assert_eq!(
            failure_note(Some("Background command"), "exit code 1\nx"),
            "exit code 1"
        );
    }
}

#[cfg(test)]
mod failure_row_tests {
    use std::collections::HashMap;

    use ghostex_gx_protocol::ChatBlock;
    use serde_json::json;

    use crate::transcript::tool_fold::pair_tool_blocks;
    use crate::transcript::transcript_rows::tool_rows;

    fn row(name: &str, output: &str, is_error: bool) -> serde_json::Value {
        let blocks = [
            ChatBlock::ToolCall {
                name: name.to_string(),
                input: json!({ "command": "gh issue list", "description": "List issues" }),
                call_id: Some("c1".to_string()),
            },
            ChatBlock::ToolResult {
                output: output.to_string(),
                is_error: is_error.then_some(true),
                call_id: Some("c1".to_string()),
                patch: None,
            },
        ];
        let pairs = pair_tool_blocks(blocks.iter());
        tool_rows(&pairs, "", None, &HashMap::new()).remove(0)
    }

    #[test]
    fn rows_show_no_exit_code_for_a_failed_command_and_keep_other_summaries() {
        let failed_bash = row("Bash", "Exit code 1\nboom", true);
        assert_eq!(failed_bash["failure"], "");
        assert_eq!(failed_bash["status"], "failed");
        assert!(failed_bash["hasDetail"].as_bool().unwrap());
        assert_eq!(
            row("Read", "File does not exist.", true)["failure"],
            "File does not exist."
        );
        let done = row("Bash", "Exit code 1\nnot an error result", false);
        assert_eq!(done["failure"], "");
        assert_eq!(done["status"], "done");
    }
}
