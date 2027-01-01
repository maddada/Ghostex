//! CDXC:SessionStatus 2026-09-10 WHY:
//! Claude persists async launch IDs, terminal task notifications and child turn boundaries. The current terminal roster controls idle-child visibility; persisted lifecycle evidence controls working state, so retained footer rows cannot resurrect completed work.

use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use crate::session_chat::{
    read_transcript_file_version, SessionChatTranscriptAgent, TranscriptFileVersion,
    MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES,
};
use crate::session_chat_agent_fleet::{SessionChatAgentFleet, SessionChatSubAgent};
use crate::session_chat_fleet_transcript::{latest_child_turn, parse_time, timestamp, ChildTurn};
use crate::transcript_incremental::{
    adaptive_buf_reader_capacity, read_bounded_jsonl_line, BoundedLine, PathSlots, TranscriptSeam,
};

mod kept;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Launch {
    name: Option<String>,
    task: Option<String>,
    at: i64,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Child {
    launch: Launch,
    turn: Option<ChildTurn>,
    launched_at: Option<i64>,
    model: crate::session_chat_subagent::model::SubagentModel,
    /// A finished agent of a workflow that is still running, which the footer still counts.
    resident: bool,
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Parent {
    launches: HashMap<String, Launch>,
    children: HashMap<String, Child>,
    queued_notifications: HashMap<String, VecDeque<i64>>,
    started_at: Option<i64>,
    workflows: crate::session_chat_claude_workflows::WorkflowRuns,
    background: crate::session_chat_claude_background::ClaudeBackgroundLaunches,
    /// TaskStop calls awaiting their result: tool use id to the `task_id` the lead passed.
    stop_requests: HashMap<String, Option<String>>,
    /// Agent-team teammates by name and by `name@team`, to their agent id.
    teammates: HashMap<String, String>,
    /// How far the process starts Ghostex recorded for this conversation are applied.
    starts: crate::hookless_activity::ProcessStartCursor,
}

struct ParentCacheEntry {
    version: TranscriptFileVersion,
    consumed_to: u64,
    seam: TranscriptSeam,
    applied_starts: Vec<crate::hookless_activity::ClaudeProcessStart>,
    parent: Arc<Parent>,
    kept: kept::Written,
}

fn text(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn terminal_status(status: &str) -> bool {
    matches!(
        status,
        "completed" | "failed" | "killed" | "stopped" | "cancelled" | "canceled"
    )
}

fn apply_turn(child: &mut Child, working: bool, at: i64) {
    if child.turn.as_ref().is_some_and(|turn| turn.timestamp > at) {
        return;
    }
    let started_at = child
        .turn
        .as_ref()
        .filter(|turn| turn.working && working)
        .map_or(at, |turn| turn.started_at);
    child.turn = Some(ChildTurn {
        working,
        timestamp: at,
        started_at,
    });
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split_once(&format!("<{name}>"))?
        .1
        .split_once(&format!("</{name}>"))
        .map(|(value, _)| value.trim())
}

fn notifications(parent: &mut Parent, content: &str, at: i64, queued: bool) {
    // A real user can quote a notification. Only harness envelopes are lifecycle evidence.
    if !content.trim_start().starts_with("<task-notification>") {
        return;
    }
    for part in content.split("<task-notification>").skip(1) {
        let Some((body, _)) = part.split_once("</task-notification>") else {
            continue;
        };
        let (Some(id), Some(status)) = (tag(body, "task-id"), tag(body, "status")) else {
            continue;
        };
        if terminal_status(status) {
            parent.background.finish(id);
            // Delivery can follow a resumed turn. Match each queued envelope, not task IDs,
            // because the same child may finish repeatedly, and retain its original event time.
            let key = body.split_whitespace().collect::<Vec<_>>().join(" ");
            let at = if queued {
                parent
                    .queued_notifications
                    .entry(key)
                    .or_default()
                    .push_back(at);
                at
            } else {
                let original = parent
                    .queued_notifications
                    .get_mut(&key)
                    .and_then(VecDeque::pop_front);
                if parent
                    .queued_notifications
                    .get(&key)
                    .is_some_and(VecDeque::is_empty)
                {
                    parent.queued_notifications.remove(&key);
                }
                original.unwrap_or(at)
            };
            if parent.workflows.finish(id, at, status) {
                continue;
            }
            apply_turn(
                parent.children.entry(id.to_string()).or_default(),
                false,
                at,
            );
        }
    }
}

/// CDXC:SessionStatus 2026-10-19 WHY:
/// Claude sends no task-notification when an agent-team teammate (`in_process_teammate`) is stopped, and the teammate's own transcript just ends mid-turn, so its last persisted turn reads as working forever (GitHub #259). The lead's transcript holds the real signal: the successful TaskStop result, and the "N background agents were stopped by the user: "…"" notice that Claude's stop-all-agents writes, which names each agent by its description. Settle the child at that moment; a later turn of its own still wins.
fn settle_stopped(parent: &mut Parent, id: &str, at: i64) {
    if let Some(child) = parent.children.get_mut(id) {
        apply_turn(child, false, at);
    }
}

/// The child a successful TaskStop result names: its agent id, the name or `name@team` the lead
/// passed, or else the one child launched with the stopped task's description.
fn stopped_child(parent: &Parent, request: Option<&str>, result: &Value) -> Option<String> {
    let known = |id: &str| parent.children.contains_key(id).then(|| id.to_string());
    result
        .get("task_id")
        .and_then(Value::as_str)
        .and_then(known)
        .or_else(|| request.and_then(known))
        .or_else(|| request.and_then(|name| parent.teammates.get(name).cloned()))
        .or_else(|| {
            let command = result.get("command").and_then(Value::as_str)?;
            let mut matches = parent
                .children
                .iter()
                .filter(|(_, child)| child.launch.task.as_deref() == Some(command));
            let (id, _) = matches.next()?;
            matches.next().is_none().then(|| id.clone())
        })
}

/// Every agent a "… stopped by the user: "a", "b"" notice names, by launch description.
fn stopped_by_user(parent: &mut Parent, content: &str, at: i64) {
    let Some((_, names)) = content.split_once("stopped by the user") else {
        return;
    };
    let descriptions: Vec<&str> = names.split('"').skip(1).step_by(2).collect();
    let ids: Vec<String> = parent
        .children
        .iter()
        .filter(|(_, child)| {
            child
                .launch
                .task
                .as_deref()
                .is_some_and(|task| descriptions.contains(&task))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in ids {
        settle_stopped(parent, &id, at);
    }
}

/// A Claude process took the conversation over at `start.at`: children before it are not this
/// process's, and a new process has none of the old one's shells.
fn process_started(parent: &mut Parent, start: crate::hookless_activity::ClaudeProcessStart) {
    parent.started_at = Some(parent.started_at.map_or(start.at, |at| at.max(start.at)));
    if start.source.new_process() {
        parent.background.process_started();
    }
}

/// Applies the recorded process starts due by `upto`, in transcript order.
fn apply_process_starts(
    parent: &mut Parent,
    starts: &[crate::hookless_activity::ClaudeProcessStart],
    upto: i64,
) {
    for start in parent.starts.due(starts, upto) {
        process_started(parent, start);
    }
}

/// CDXC:SessionStatus 2026-11-02 DECISION:
/// User, asked how to close the gaps that keep Claude's hooks installed: "Everything, including Windows". A teammate whose last answer was written with `stop_reason: null` stayed "running" unless the `TeammateIdle` hook line ended its turn (GitHub #259). With no hooks, the lead's transcript still says it: Claude delivers each idle teammate's `{"type":"idle_notification","from":<name>,"timestamp":…}` to the lead inside a `<teammate-message>`, as a user row, a queued command or an enqueued prompt. The teammate's turn ends at that timestamp; a later turn of its own still wins.
fn teammate_idle(parent: &mut Parent, content: &str, at: i64) {
    for part in content.split("<teammate-message").skip(1) {
        let Some((head, rest)) = part.split_once('>') else {
            continue;
        };
        let Some((body, _)) = rest.split_once("</teammate-message>") else {
            continue;
        };
        let Ok(message) = serde_json::from_str::<Value>(body.trim()) else {
            continue;
        };
        if message.get("type").and_then(Value::as_str) != Some("idle_notification") {
            continue;
        }
        let name = text(message.get("from")).or_else(|| {
            head.split_once("teammate_id=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map(|(name, _)| name.to_string())
        });
        let Some(id) = name.and_then(|name| parent.teammates.get(&name).cloned()) else {
            continue;
        };
        let at = message
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_time)
            .unwrap_or(at);
        settle_stopped(parent, &id, at);
    }
}

/// Every `<teammate-message>` a lead's record carries, wherever Claude put it.
fn teammate_messages(parent: &mut Parent, record: &Value, at: i64) {
    let mut contents: Vec<&str> = Vec::new();
    match record.get("type").and_then(Value::as_str) {
        Some("user") => match record.pointer("/message/content") {
            Some(Value::String(content)) => contents.push(content),
            Some(Value::Array(blocks)) => contents.extend(
                blocks
                    .iter()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|block| block.get("text").and_then(Value::as_str)),
            ),
            _ => {}
        },
        Some("queue-operation") => contents.extend(record.get("content").and_then(Value::as_str)),
        Some("attachment") => {
            contents.extend(record.pointer("/attachment/prompt").and_then(Value::as_str))
        }
        _ => {}
    }
    for content in contents {
        if content.contains("idle_notification") {
            teammate_idle(parent, content, at);
        }
    }
}

/// Keeping something else or a new kind of record: raise `FORMAT` in session_chat_claude_fleet/kept.rs.
/// Its test sees only the records of its example chat.
fn read_parent_record(parent: &mut Parent, record: &Value) {
    let Some(at) = timestamp(record) else {
        return;
    };
    // The hook line an old transcript holds; the observer's own record of the same start arrives
    // through `apply_process_starts`.
    if crate::hookless_activity::claude_hook_line_start(record).is_some() {
        parent.started_at = Some(at);
    }
    parent.background.observe(record, at);
    teammate_messages(parent, record, at);
    let blocks = record.pointer("/message/content").and_then(Value::as_array);
    if let Some(blocks) = blocks {
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("tool_use")
                && matches!(
                    block.get("name").and_then(Value::as_str),
                    Some("Agent" | "Task")
                )
            {
                if let Some(id) = text(block.get("id")) {
                    parent.launches.insert(
                        id,
                        Launch {
                            at,
                            name: text(block.pointer("/input/name"))
                                .or_else(|| text(block.pointer("/input/subagent_type"))),
                            task: text(block.pointer("/input/description")),
                        },
                    );
                }
            }
            if block.get("type").and_then(Value::as_str) == Some("tool_use")
                && block.get("name").and_then(Value::as_str) == Some("Workflow")
            {
                if let (Some(id), Some(input)) = (text(block.get("id")), block.get("input")) {
                    parent.workflows.call(&id, input);
                }
            }
            if block.get("type").and_then(Value::as_str) == Some("tool_use")
                && block.get("name").and_then(Value::as_str) == Some("TaskStop")
            {
                if let Some(id) = text(block.get("id")) {
                    let task = text(block.pointer("/input/task_id"))
                        .or_else(|| text(block.pointer("/input/shell_id")));
                    parent.stop_requests.insert(id, task);
                }
            }
        }
    }
    if let Some(result) = record.get("toolUseResult") {
        let call_id = blocks.and_then(|blocks| {
            blocks
                .iter()
                .find_map(|block| block.get("tool_use_id").and_then(Value::as_str))
        });
        parent.workflows.launch(result, at, call_id);
    }
    if let Some(id) = text(record.pointer("/toolUseResult/agentId")) {
        let launch = blocks
            .and_then(|blocks| {
                blocks.iter().find_map(|block| {
                    block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .and_then(|id| parent.launches.get(id))
                })
            })
            .cloned();
        let child = parent.children.entry(id).or_default();
        child.launched_at.get_or_insert(at);
        if let Some(launch) = launch {
            child.launch = launch;
        }
        child.launch.task =
            text(record.pointer("/toolUseResult/description")).or(child.launch.task.take());
        if let Some(status) = record
            .pointer("/toolUseResult/status")
            .and_then(Value::as_str)
        {
            if status == "async_launched" || terminal_status(status) {
                apply_turn(child, status == "async_launched", at);
            }
        }
    }
    if record
        .pointer("/toolUseResult/status")
        .and_then(Value::as_str)
        == Some("teammate_spawned")
    {
        if let Some(id) = text(record.pointer("/toolUseResult/agentId")) {
            for key in ["/toolUseResult/name", "/toolUseResult/teammate_id"] {
                if let Some(name) = text(record.pointer(key)) {
                    parent.teammates.insert(name, id.clone());
                }
            }
        }
    }
    if let (Some(result), Some(blocks)) = (
        record
            .get("toolUseResult")
            .filter(|result| result.get("task_type").is_some()),
        blocks,
    ) {
        let request = blocks.iter().find_map(|block| {
            block
                .get("tool_use_id")
                .and_then(Value::as_str)
                .and_then(|id| parent.stop_requests.remove(id))
        });
        if let Some(request) = request {
            // A stopped workflow gets no task-notification either (GitHub #676).
            let task = text(result.get("task_id")).or_else(|| request.clone());
            let workflow = task.is_some_and(|task| parent.workflows.stopped(&task, at));
            if let Some(id) = (!workflow)
                .then(|| stopped_child(parent, request.as_deref(), result))
                .flatten()
            {
                settle_stopped(parent, &id, at);
            }
        }
    }
    if record.get("type").and_then(Value::as_str) == Some("user")
        && (record.pointer("/origin/kind").and_then(Value::as_str) == Some("task-notification")
            || record.get("queueSkipAttachments").and_then(Value::as_bool) == Some(true)
            || record.get("promptSource").and_then(Value::as_str) == Some("queued"))
    {
        let harness =
            record.pointer("/origin/kind").and_then(Value::as_str) == Some("task-notification");
        if let Some(content) = record.pointer("/message/content").and_then(Value::as_str) {
            notifications(parent, content, at, false);
            if harness {
                stopped_by_user(parent, content, at);
            }
        }
        if let Some(blocks) = blocks {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(content) = block.get("text").and_then(Value::as_str) {
                        notifications(parent, content, at, false);
                        if harness {
                            stopped_by_user(parent, content, at);
                        }
                    }
                }
            }
        }
    }
    // A notice the lead absorbs mid-turn is written only as this attachment, never as a user row.
    if let Some(content) = record
        .get("attachment")
        .and_then(crate::session_chat_claude_background::queued_task_notification)
    {
        // Only the background shells end here: a subagent's turn keeps the enqueue/user-row
        // timing above, which some notices also have. The plain "stopped by the user" notice has
        // no envelope and only reaches `stopped_by_user`.
        let envelopes = content.trim_start().starts_with("<task-notification>");
        for part in content
            .split("<task-notification>")
            .skip(1)
            .filter(|_| envelopes)
        {
            let Some((body, _)) = part.split_once("</task-notification>") else {
                continue;
            };
            if let (Some(id), Some(status)) = (tag(body, "task-id"), tag(body, "status")) {
                if terminal_status(status) {
                    parent.background.finish(id);
                }
            }
        }
        stopped_by_user(parent, content, at);
    }
    // Completion is known when Claude queues the notification, before the lead consumes it.
    if record.get("type").and_then(Value::as_str) == Some("queue-operation")
        && record.get("operation").and_then(Value::as_str) == Some("enqueue")
    {
        if let Some(content) = record.get("content").and_then(Value::as_str) {
            notifications(parent, content, at, true);
        }
    }
}

/// Cheap prefilter matching every marker that `read_parent_record` or
/// `ClaudeBackgroundLaunches::observe` can inspect. Lines without any of these markers cannot
/// change `Parent` (and any pending process starts are applied on the next matching record or
/// at `i64::MAX` after the loop), so giant `Read`/`Grep`/`progress` rows skip `serde_json`.
/// A new marker also needs a higher `FORMAT` in session_chat_claude_fleet/kept.rs.
fn parent_line_may_be_relevant(line: &[u8], has_pending_background: bool) -> bool {
    let text = String::from_utf8_lossy(line);
    const MARKERS: &[&str] = &[
        "SessionStart:",
        "toolUseResult",
        "task-notification",
        "stopped by the user",
        "idle_notification",
        "\"Agent\"",
        "\"Task\"",
        "\"Workflow\"",
        "\"TaskStop\"",
        "\"Bash\"",
        "\"PowerShell\"",
        "\"Monitor\"",
    ];
    MARKERS.iter().any(|marker| text.contains(marker))
        || (has_pending_background && text.contains("\"tool_result\""))
}

/// The lead's transcript read from where the last read stopped.
///
/// CDXC:SessionStatus 2026-11-04 WHY:
/// A transcript can hold a line that is not JSON: after an interrupted write Windows left a 275 MB Claude transcript with two lines of nothing but NUL bytes (1.5 MB and 0.3 MB, measured 2026-11-04). Failing the whole read on such a line kept nothing of it, so every follower tick, fleet refresh and workflow-card read parsed the 200 MB before it again, about one CPU core of gxserver continuously. A complete line that does not parse is passed over and the read goes on.
///
/// CDXC:SessionStatus 2026-12-08 WHY:
/// The read state is kept per transcript, one reader at a time, and only the least recently read transcript is dropped when the cache is full. The cache used to empty itself completely at 128 transcripts and let every caller start its own read: with 139 Claude sessions the option detector's sweep emptied it every pass, so 598 MB and 357 MB coordinator transcripts were parsed again from the first byte by several readers at once (about 48 MB/s read for hours, 4 GB of memory, and requests stalled 16 to 160 s behind the CPU and memory pressure). Measured on a test server with the 598 MB transcript and 150 sessions: 34.7 GB read by this function in 3 minutes.
///
/// CDXC:SessionStatus 2026-12-28 WHY:
/// Three residual re-read loops survived that fix (W130, Refs #2587): (1) a line over 16 MiB
/// returned `Err` without advancing `consumed_to`, so every 5s poll re-read the same 16 MiB via
/// 2,048 8 KiB syscalls forever — complete oversized lines are now skipped cleanly like non-JSON
/// lines via `read_bounded_jsonl_line`; (2) a same-size mtime/ctime bump failed the strict
/// `entry.version.size < version.size` check and re-read from byte 0 — resuming now checks
/// `consumed_to <= version.size` plus `TranscriptSeam` head+tail bytes so rewrites/swaps/shrinks
/// still reset while unchanged bytes do not; (3) `read_parent_records` now uses a 256 KiB adaptive
/// `BufReader` and prefilters irrelevant lines before `serde_json::from_slice`.
fn read_parent(path: &Path) -> anyhow::Result<Arc<Parent>> {
    let slot = parent_slot(path);
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    read_parent_into(&mut guard, path, kept::folder().as_deref())
}

/// Reads on from what `slot` holds, or after a start of gxserver from what `kept_in` does.
fn read_parent_into(
    slot: &mut Option<ParentCacheEntry>,
    path: &Path,
    kept_in: Option<&Path>,
) -> anyhow::Result<Arc<Parent>> {
    let version = read_transcript_file_version(path)?;
    // Read even when the file is unchanged: a process may have started on it since.
    let starts = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(crate::hookless_activity::read_claude_process_starts)
        .unwrap_or_default();
    if let Some(entry) = slot.as_mut() {
        if entry.version == version && entry.applied_starts == starts {
            kept::save(kept_in, path, entry);
            return Ok(Arc::clone(&entry.parent));
        }
    }
    let mut file = File::open(path)?;
    if slot.is_none() {
        *slot = kept_in.and_then(|folder| kept::restore(folder, path, &file, &version));
    }
    let can_resume = slot.as_ref().is_some_and(|entry| {
        entry.version.identity == version.identity
            && entry.consumed_to <= version.size
            && entry.seam.matches(&file, entry.consumed_to)
    });
    let entry = if can_resume {
        slot.take().expect("checked above")
    } else {
        ParentCacheEntry {
            version: TranscriptFileVersion {
                identity: version.identity.clone(),
                size: 0,
                mtime_ms: i128::MIN,
                ctime_ms: i128::MIN,
            },
            consumed_to: 0,
            seam: TranscriptSeam::default(),
            applied_starts: Vec::new(),
            parent: Arc::new(Parent::default()),
            kept: kept::Written::default(),
        }
    };
    // What was read before an error is kept, so the next read goes on from there.
    let entry = slot.insert(entry);
    let size = version.size;
    if entry.consumed_to < size {
        read_parent_records(&mut file, entry, size, &starts)?;
    }
    entry.version = version;
    if entry.applied_starts != starts || !can_resume {
        let parent = Arc::make_mut(&mut entry.parent);
        // Starts after the newest record: the process has written nothing since.
        apply_process_starts(parent, &starts, i64::MAX);
        entry.applied_starts = starts;
    }
    kept::save(kept_in, path, entry);
    Ok(Arc::clone(&entry.parent))
}

fn read_parent_records(
    file: &mut File,
    entry: &mut ParentCacheEntry,
    size: u64,
    starts: &[crate::hookless_activity::ClaudeProcessStart],
) -> anyhow::Result<()> {
    if entry.consumed_to >= size {
        return Ok(());
    }
    let remaining = size.saturating_sub(entry.consumed_to);
    let parent = Arc::make_mut(&mut entry.parent);
    file.seek(SeekFrom::Start(entry.consumed_to))?;
    let mut reader = BufReader::with_capacity(
        adaptive_buf_reader_capacity(remaining),
        file.by_ref().take(remaining),
    );
    let mut bytes = Vec::new();
    let mut read_result = Ok(());
    loop {
        match read_bounded_jsonl_line(
            &mut reader,
            &mut bytes,
            MAX_SESSION_CHAT_TRANSCRIPT_RECORD_BYTES,
        ) {
            Ok(BoundedLine::Eof) => break,
            Ok(BoundedLine::Oversized { bytes_read }) => {
                // Complete oversized lines (e.g. >16 MiB file-history snapshots) hold no fleet
                // lifecycle signal; advance past them so later turns are not blocked forever.
                entry.consumed_to += bytes_read;
            }
            Ok(BoundedLine::Line { bytes_read }) => {
                if parent_line_may_be_relevant(&bytes, parent.background.has_pending()) {
                    // A complete line that is not JSON never becomes JSON, so it is passed over like a blank one.
                    if let Ok(record) = serde_json::from_slice::<Value>(&bytes) {
                        if let Some(at) = timestamp(&record) {
                            apply_process_starts(parent, starts, at);
                        }
                        read_parent_record(parent, &record);
                    }
                }
                entry.consumed_to += bytes_read;
            }
            Err(error) => {
                read_result = Err(error.into());
                break;
            }
        }
    }
    if let Ok(seam) = TranscriptSeam::capture(file, entry.consumed_to) {
        entry.seam = seam;
    }
    read_result
}

type ParentSlot = Arc<Mutex<Option<ParentCacheEntry>>>;

const PARENT_CACHE_CAPACITY: usize = 1024;
const SUBAGENTS_DIR_CACHE_CAPACITY: usize = 1024;
const SUBAGENT_META_CACHE_CAPACITY: usize = 1024;

#[derive(Clone, PartialEq, Eq)]
struct FileStamp {
    modified: Option<std::time::SystemTime>,
    len: u64,
}

impl FileStamp {
    fn from_metadata(meta: &fs::Metadata) -> Self {
        Self {
            modified: meta.modified().ok(),
            len: meta.len(),
        }
    }
}

#[derive(Default)]
struct SubagentsDirCache {
    clock: u64,
    entries: HashMap<PathBuf, (FileStamp, Vec<(String, PathBuf)>, u64)>,
}

fn read_subagent_jsonl_files(directory: &Path) -> anyhow::Result<Vec<(String, PathBuf)>> {
    let stamp = match fs::metadata(directory) {
        Ok(meta) => FileStamp::from_metadata(&meta),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    static DIR_CACHE: OnceLock<Mutex<SubagentsDirCache>> = OnceLock::new();
    let cache = DIR_CACHE.get_or_init(Mutex::default);
    if let Ok(mut guard) = cache.lock() {
        guard.clock += 1;
        let clock = guard.clock;
        if let Some((cached_stamp, files, used)) = guard.entries.get_mut(directory) {
            if *cached_stamp == stamp {
                *used = clock;
                return Ok(files.clone());
            }
        }
    }
    let mut found = Vec::new();
    let files = match fs::read_dir(directory) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.into()),
    };
    for entry in files {
        let entry = entry?;
        let filename = entry.file_name();
        let Some(id) = filename
            .to_str()
            .and_then(|s| s.strip_prefix("agent-"))
            .and_then(|s| s.strip_suffix(".jsonl"))
        else {
            continue;
        };
        if !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            continue;
        }
        found.push((id.to_string(), entry.path()));
    }
    if let Ok(mut guard) = cache.lock() {
        guard.clock += 1;
        let clock = guard.clock;
        if guard.entries.len() >= SUBAGENTS_DIR_CACHE_CAPACITY
            && !guard.entries.contains_key(directory)
        {
            if let Some(oldest) = guard
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| k.clone())
            {
                guard.entries.remove(&oldest);
            }
        }
        guard
            .entries
            .insert(directory.to_path_buf(), (stamp, found.clone(), clock));
    }
    Ok(found)
}

#[derive(Clone, Default)]
struct CachedSubagentMeta {
    tool_use_id: Option<String>,
    agent_type: Option<String>,
    description: Option<String>,
}

#[derive(Default)]
struct SubagentMetaCache {
    clock: u64,
    entries: HashMap<PathBuf, (FileStamp, CachedSubagentMeta, u64)>,
}

fn read_subagent_meta(meta_path: &Path) -> anyhow::Result<Option<CachedSubagentMeta>> {
    let stamp = match fs::metadata(meta_path) {
        Ok(meta) => FileStamp::from_metadata(&meta),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    static META_CACHE: OnceLock<Mutex<SubagentMetaCache>> = OnceLock::new();
    let cache = META_CACHE.get_or_init(Mutex::default);
    if let Ok(mut guard) = cache.lock() {
        guard.clock += 1;
        let clock = guard.clock;
        if let Some((cached_stamp, parsed, used)) = guard.entries.get_mut(meta_path) {
            if *cached_stamp == stamp {
                *used = clock;
                return Ok(Some(parsed.clone()));
            }
        }
    }
    let file = match File::open(meta_path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut bytes = Vec::new();
    file.take(64 * 1024).read_to_end(&mut bytes)?;
    let value = serde_json::from_slice::<Value>(&bytes)?;
    let parsed = CachedSubagentMeta {
        tool_use_id: value
            .get("toolUseId")
            .and_then(Value::as_str)
            .map(str::to_string),
        agent_type: text(value.get("agentType")),
        description: text(value.get("description")),
    };
    if let Ok(mut guard) = cache.lock() {
        guard.clock += 1;
        let clock = guard.clock;
        if guard.entries.len() >= SUBAGENT_META_CACHE_CAPACITY
            && !guard.entries.contains_key(meta_path)
        {
            if let Some(oldest) = guard
                .entries
                .iter()
                .min_by_key(|(_, (_, _, used))| *used)
                .map(|(k, _)| k.clone())
            {
                guard.entries.remove(&oldest);
            }
        }
        guard
            .entries
            .insert(meta_path.to_path_buf(), (stamp, parsed.clone(), clock));
    }
    Ok(Some(parsed))
}

/// The transcript's read state; callers of one transcript take turns on it.
fn parent_slot(path: &Path) -> ParentSlot {
    static SLOTS: OnceLock<Mutex<PathSlots<Option<ParentCacheEntry>>>> = OnceLock::new();
    SLOTS
        .get_or_init(|| Mutex::new(PathSlots::new(PARENT_CACHE_CAPACITY)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .slot(path)
}

/// The Workflow launches the parent transcript recorded, for the chat's workflow cards.
pub(crate) fn read_claude_workflow_runs(
    path: &Path,
) -> anyhow::Result<crate::session_chat_claude_workflows::WorkflowRuns> {
    Ok(read_parent(path)?.workflows.clone())
}

/// The background shells and monitors still running in this session, at most `count` (the footer's).
pub(crate) fn read_claude_background_tasks(
    session: &Value,
    count: u64,
) -> anyhow::Result<Vec<crate::session_chat_terminal_activity::SessionChatBackgroundTask>> {
    let Some(path) = session
        .pointer("/runtimeSettings/agentSessionPath")
        .and_then(Value::as_str)
    else {
        return Ok(Vec::new());
    };
    let parent = read_parent(Path::new(path))?;
    let boundary = session
        .pointer("/runtimeSettings/sessionChatClaudeStartedAt")
        .and_then(Value::as_str)
        .and_then(parse_time)
        .unwrap_or(0);
    let ended = crate::session_chat_claude_background::ended_ids(Path::new(path));
    Ok(parent.background.running(count, boundary, &ended))
}

pub(crate) fn read_claude_fleet(
    session: &Value,
    observation: crate::session_chat_fleet_progress::ScreenObservation<'_>,
) -> anyhow::Result<Option<SessionChatAgentFleet>> {
    if session.get("lifecycleState").and_then(Value::as_str) != Some("running") {
        return Ok(None);
    }
    let Some(path) = session
        .pointer("/runtimeSettings/agentSessionPath")
        .and_then(Value::as_str)
    else {
        return Ok(None);
    };
    let root = Path::new(path);
    let parent = read_parent(root)?;
    let mut children = parent.children.clone();
    let directory = root.with_extension("").join("subagents");
    for (id, entry_path) in read_subagent_jsonl_files(&directory)? {
        let metadata = read_subagent_meta(&entry_path.with_extension("meta.json"))?;
        // The directory also contains internal prompt-suggestion transcripts, without launch metadata.
        if !children.contains_key(&id)
            && metadata
                .as_ref()
                .and_then(|m| m.tool_use_id.as_deref())
                .is_none()
        {
            continue;
        }
        let launch = metadata
            .as_ref()
            .and_then(|m| m.tool_use_id.as_deref())
            .and_then(|id| parent.launches.get(id))
            .cloned();
        let child = children.entry(id).or_default();
        child.model = crate::session_chat_subagent::model::read(
            &entry_path,
            SessionChatTranscriptAgent::Claude,
        )?;
        if let Some(launch) = launch {
            child.launched_at.get_or_insert(launch.at);
            child.launch = launch;
        }
        if let Some(meta) = metadata {
            child.launch.name = meta.agent_type.or(child.launch.name.take());
            child.launch.task = child.launch.task.take().or(meta.description);
        }
        if let Some(turn) = latest_child_turn(&entry_path, SessionChatTranscriptAgent::Claude)? {
            if child
                .turn
                .as_ref()
                .is_none_or(|old| turn.timestamp >= old.timestamp)
            {
                child.turn = Some(turn);
            }
        }
    }
    for agent in parent.workflows.running_agents(&root.with_extension(""))? {
        let child = children.entry(agent.id).or_default();
        child.model = crate::session_chat_subagent::model::read(
            &agent.path,
            SessionChatTranscriptAgent::Claude,
        )?;
        child.launched_at = agent.launched_at;
        child.launch = Launch {
            name: Some(agent.run.name),
            task: agent.label,
            at: agent.launched_at.unwrap_or(agent.run.launched_at),
        };
        child.turn = latest_child_turn(&agent.path, SessionChatTranscriptAgent::Claude)?;
        // The run took this agent's result: it is over whatever its own last record says.
        if agent.returned {
            if let Some(turn) = child.turn.as_mut() {
                turn.working = false;
            }
        }
        // An agent the resumed run answered from its cache belongs to an earlier launch.
        child.resident = child
            .turn
            .as_ref()
            .is_some_and(|turn| turn.timestamp >= agent.run.launched_at);
    }
    let hook_started = session
        .pointer("/runtimeSettings/sessionChatClaudeStartedAt")
        .and_then(Value::as_str)
        .and_then(parse_time);
    let boundary = parent
        .started_at
        .into_iter()
        .chain(hook_started)
        .max()
        .unwrap_or(0);
    let mut current: Vec<_> = children
        .into_iter()
        .filter_map(|(id, child)| {
            let turn = child.turn.filter(|turn| turn.timestamp >= boundary)?;
            Some((
                id,
                child.launch,
                turn,
                child.launched_at,
                child.model,
                child.resident,
            ))
        })
        .collect();
    if current.is_empty() {
        return Ok(None);
    }
    let (_, process_started) =
        crate::session_chat_fleet_process::current_process_for_display(session, "claude")?;
    current.retain(|(_, _, turn, _, _, _)| turn.timestamp >= process_started);
    current.sort_by(|a, b| {
        a.2.started_at
            .cmp(&b.2.started_at)
            .then_with(|| a.0.cmp(&b.0))
    });
    let now = chrono::Utc::now().timestamp_millis();
    let children = current
        .into_iter()
        .map(|(id, launch, turn, launched_at, model, resident)| {
            let end = if turn.working { now } else { turn.timestamp };
            crate::session_chat_fleet_progress::ClaudeChild {
                launched_at,
                sampled_at: end,
                resident,
                agent: SessionChatSubAgent {
                    id: Some(id.clone()),
                    started_at: turn.started_at,
                    working: turn.working,
                    // A finished agent of a workflow still running; an idle child the footer still lists can be woken again.
                    done: resident && !turn.working,
                    name: launch.name.unwrap_or(id),
                    model: model.model,
                    effort: model.effort,
                    task: launch.task,
                    elapsed_seconds: Some(
                        end.saturating_sub(launched_at.unwrap_or(turn.started_at))
                            .max(0) as u64
                            / 1000,
                    ),
                    tokens: None,
                    nested: None,
                },
            }
        })
        .collect::<Vec<_>>();
    let agents = crate::session_chat_fleet_progress::reconcile(children, observation);
    Ok((!agents.is_empty()).then(|| SessionChatAgentFleet::new(agents)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hookless_activity::{ClaudeProcessStart, ProcessStartCursor};
    use serde_json::json;

    fn at(second: u32) -> String {
        format!("2026-11-02T10:00:{second:02}.000Z")
    }

    fn ms(second: u32) -> i64 {
        parse_time(&at(second)).unwrap()
    }

    /// Reads records in order with the process starts Ghostex recorded, as `read_parent` does.
    fn read(records: &[Value], starts: &[ClaudeProcessStart]) -> Parent {
        let mut parent = Parent {
            starts: ProcessStartCursor::default(),
            ..Parent::default()
        };
        for record in records {
            if let Some(at) = timestamp(record) {
                apply_process_starts(&mut parent, starts, at);
            }
            read_parent_record(&mut parent, record);
        }
        apply_process_starts(&mut parent, starts, i64::MAX);
        parent
    }

    fn spawn_teammate(second: u32) -> [Value; 2] {
        [
            json!({"type": "assistant", "timestamp": at(second), "message": {"content": [{"type": "tool_use", "id": "toolu_q", "name": "Agent", "input": {"name": "quick", "description": "capsule test quick"}}]}}),
            json!({"type": "user", "timestamp": at(second + 1), "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_q"}]}, "toolUseResult": {"status": "teammate_spawned", "agentId": "aquick-1f17", "name": "quick", "teammate_id": "quick@session-8145b258"}}),
        ]
    }

    /// GitHub #259 with no hooks: the teammate's own file ends on an answer with a null stop
    /// reason and no `TeammateIdle` line; the lead's idle notification ends its turn.
    #[test]
    fn a_teammates_idle_notification_ends_its_turn_without_hooks() {
        let [launch, spawned] = spawn_teammate(1);
        let idle = json!({"type": "user", "timestamp": at(9), "message": {"content": format!(
            "Another Claude session sent a message:\n<teammate-message teammate_id=\"quick\" color=\"green\">\n{{\"type\":\"idle_notification\",\"from\":\"quick\",\"timestamp\":\"{}\",\"idleReason\":\"available\",\"result\":\"done\"}}\n</teammate-message>",
            at(8)
        )}});
        let parent = read(&[launch.clone(), spawned.clone()], &[]);
        assert!(parent.children["aquick-1f17"].turn.is_none());
        let parent = read(&[launch.clone(), spawned.clone(), idle], &[]);
        let turn = parent.children["aquick-1f17"].turn.clone().unwrap();
        assert!(!turn.working);
        assert_eq!(turn.timestamp, ms(8));

        // Queued while the lead was busy: the enqueued prompt carries it.
        let queued = json!({"type": "queue-operation", "operation": "enqueue", "timestamp": at(9), "content": format!(
            "<teammate-message teammate_id=\"quick\">\n{{\"type\":\"idle_notification\",\"from\":\"quick\",\"timestamp\":\"{}\"}}\n</teammate-message>",
            at(7)
        )});
        let parent = read(&[launch, spawned, queued], &[]);
        assert_eq!(
            parent.children["aquick-1f17"]
                .turn
                .as_ref()
                .map(|turn| (turn.working, turn.timestamp)),
            Some((false, ms(7)))
        );
    }

    #[test]
    fn a_recorded_process_start_resets_shells_like_the_hook_line_did() {
        let shell = |second: u32, id: &str, task: &str| {
            [
                json!({"type": "assistant", "timestamp": at(second), "message": {"content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "sleep 600", "description": task, "run_in_background": true}}]}}),
                json!({"type": "user", "timestamp": at(second + 1), "message": {"content": [{"type": "tool_result", "tool_use_id": id}]}, "toolUseResult": {"backgroundTaskId": task}}),
            ]
        };
        let [a, b] = shell(1, "toolu_a", "old-shell");
        let [c, d] = shell(20, "toolu_c", "new-shell");
        let records = [a, b, c, d];
        let titles = |parent: &Parent| {
            parent
                .background
                .running(10, 0, &Default::default())
                .into_iter()
                .map(|task| task.title)
                .collect::<Vec<_>>()
        };
        // No hook lines and no recorded start: both shells read as running.
        assert_eq!(titles(&read(&records, &[])), vec!["old-shell", "new-shell"]);
        // Claude was resumed between the two launches: only the new one is.
        let resumed = ClaudeProcessStart {
            at: ms(10),
            source: crate::hookless_activity::ClaudeStartSource::Resume,
        };
        let parent = read(&records, &[resumed]);
        assert_eq!(titles(&parent), vec!["new-shell"]);
        assert_eq!(parent.started_at, Some(ms(10)));
        // A start after the newest record (the resumed process wrote nothing yet) still applies.
        let later = ClaudeProcessStart {
            at: ms(40),
            ..resumed
        };
        assert!(titles(&read(&records, &[resumed, later])).is_empty());
        // A /clear keeps the process and its shells, but still bounds the children.
        let cleared = ClaudeProcessStart {
            at: ms(10),
            source: crate::hookless_activity::ClaudeStartSource::Clear,
        };
        let parent = read(&records, &[cleared]);
        assert_eq!(titles(&parent), vec!["old-shell", "new-shell"]);
        assert_eq!(parent.started_at, Some(ms(10)));
        // The hook line of an old transcript still resets them.
        let hook = json!({"type": "attachment", "timestamp": at(10), "attachment": {"type": "hook_success", "hookEvent": "SessionStart", "hookName": "SessionStart:resume"}});
        let mut with_hook = records.to_vec();
        with_hook.insert(2, hook);
        assert_eq!(titles(&read(&with_hook, &[])), vec!["new-shell"]);
    }

    fn bump_mtime(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn read_parent_skips_oversized_lines_and_handles_mtime_rewrite_swap_and_rewind() {
        use std::io::Write;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("parent.jsonl");

        let shell_line = |second: u32, id: &str, task: &str| {
            format!(
                "{}\n{}\n",
                json!({"type": "assistant", "timestamp": at(second), "message": {"content": [{"type": "tool_use", "id": id, "name": "Bash", "input": {"command": "sleep 600", "description": task, "run_in_background": true}}]}}),
                json!({"type": "user", "timestamp": at(second + 1), "message": {"content": [{"type": "tool_result", "tool_use_id": id}]}, "toolUseResult": {"backgroundTaskId": task}}),
            )
        };
        let running_ids = |parent: &Parent| {
            let mut ids: Vec<String> = parent
                .background
                .running(10, 0, &Default::default())
                .into_iter()
                .map(|t| t.title)
                .collect();
            ids.sort();
            ids
        };

        {
            let mut f = File::create(&path).unwrap();
            f.write_all(shell_line(1, "toolu_1", "before-huge").as_bytes())
                .unwrap();
            // >16 MiB line must be skipped cleanly rather than erroring forever.
            f.write_all(b"{\"type\":\"file-history-snapshot\",\"blob\":\"")
                .unwrap();
            let block = vec![b'B'; 64 * 1024];
            for _ in 0..264 {
                f.write_all(&block).unwrap();
            }
            f.write_all(b"\"}\n").unwrap();
            f.write_all(shell_line(10, "toolu_2", "after-huge").as_bytes())
                .unwrap();
        }
        bump_mtime(&path, 1_798_402_000);

        let p1 = read_parent(&path).expect("oversized line must not fail read_parent");
        assert_eq!(running_ids(&p1), vec!["after-huge", "before-huge"]);

        // Steady-state hit returns identical Arc.
        let p1_cached = read_parent(&path).unwrap();
        assert!(Arc::ptr_eq(&p1, &p1_cached));

        // Same-size mtime bump keeps the cached Arc (no full re-scan).
        bump_mtime(&path, 1_798_402_010);
        let p1_bumped = read_parent(&path).unwrap();
        assert!(Arc::ptr_eq(&p1, &p1_bumped));

        // Partial UTF-8 line write followed by completion finishes the task cleanly.
        let notif = format!(
            "{}\n",
            json!({
                "type": "user",
                "timestamp": at(20),
                "origin": {"kind": "task-notification"},
                "message": {"content": "<task-notification><task-id>before-huge</task-id><status>completed</status><summary>完了 🎉</summary></task-notification>"}
            })
        );
        let split = notif.find('🎉').unwrap() + 1;
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(&notif.as_bytes()[..split]).unwrap();
        }
        bump_mtime(&path, 1_798_402_020);
        let p_partial = read_parent(&path).unwrap();
        assert_eq!(running_ids(&p_partial), vec!["after-huge", "before-huge"]);
        // Unchanged file with trailing partial line hits fast path without re-reading.
        assert!(Arc::ptr_eq(&p_partial, &read_parent(&path).unwrap()));
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(&notif.as_bytes()[split..]).unwrap();
        }
        bump_mtime(&path, 1_798_402_030);
        assert_eq!(
            running_ids(&read_parent(&path).unwrap()),
            vec!["after-huge"]
        );

        // Rewind (shrink) drops everything past the truncated point.
        let short_a = shell_line(1, "toolu_a", "task-aaaa");
        std::fs::write(&path, &short_a).unwrap();
        bump_mtime(&path, 1_798_402_040);
        assert_eq!(running_ids(&read_parent(&path).unwrap()), vec!["task-aaaa"]);

        // Same-size in-place rewrite caught by seam verification.
        let short_b = shell_line(1, "toolu_b", "task-bbbb");
        assert_eq!(short_a.len(), short_b.len());
        std::fs::write(&path, &short_b).unwrap();
        bump_mtime(&path, 1_798_402_050);
        assert_eq!(running_ids(&read_parent(&path).unwrap()), vec!["task-bbbb"]);

        // Atomic swap (inode replacement) with identical size and mtime.
        let short_c = shell_line(1, "toolu_c", "task-cccc");
        assert_eq!(short_b.len(), short_c.len());
        let tmp = dir.path().join("swap-parent.tmp");
        std::fs::write(&tmp, &short_c).unwrap();
        bump_mtime(&tmp, 1_798_402_050);
        std::fs::rename(&tmp, &path).unwrap();
        assert_eq!(running_ids(&read_parent(&path).unwrap()), vec!["task-cccc"]);
    }

    #[test]
    fn prefilter_preserves_every_parent_record_signal() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("prefilter.jsonl");
        let [t_launch, t_spawned] = spawn_teammate(1);
        let idle = json!({"type": "user", "timestamp": at(9), "message": {"content": format!(
            "<teammate-message teammate_id=\"quick\">\n{{\"type\":\"idle_notification\",\"from\":\"quick\",\"timestamp\":\"{}\"}}\n</teammate-message>",
            at(8)
        )}});
        let noise_read = json!({"type": "assistant", "timestamp": at(11), "message": {"content": [{"type": "tool_use", "id": "toolu_r", "name": "Read", "input": {"file_path": "/tmp/foo"}}]}} );
        let noise_res = json!({"type": "user", "timestamp": at(12), "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_r", "content": "x".repeat(4096)}]}} );
        let bash_call = json!({"type": "assistant", "timestamp": at(13), "message": {"content": [{"type": "tool_use", "id": "toolu_sh", "name": "Bash", "input": {"command": "sleep 60", "description": "bg-sh", "run_in_background": true}}]}} );
        let bash_res = json!({"type": "user", "timestamp": at(14), "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_sh"}]}, "toolUseResult": {"backgroundTaskId": "sh1"}} );
        let stop_call = json!({"type": "assistant", "timestamp": at(15), "message": {"content": [{"type": "tool_use", "id": "toolu_stop", "name": "TaskStop", "input": {"task_id": "sh1"}}]}} );
        let stop_res = json!({"type": "user", "timestamp": at(16), "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_stop"}]}, "toolUseResult": {"task_id": "sh1", "task_type": "local_bash"}} );
        let wf_call = json!({"type": "assistant", "timestamp": at(17), "message": {"content": [{"type": "tool_use", "id": "toolu_wf", "name": "Workflow", "input": {"script": "echo hi"}}]}} );
        let wf_res = json!({"type": "user", "timestamp": at(18), "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_wf"}]}, "toolUseResult": {"taskType": "local_workflow", "status": "async_launched", "taskId": "wf1", "runId": "run1", "workflowName": "demo"}} );
        let records = [
            t_launch, t_spawned, idle, noise_read, noise_res, bash_call, bash_res, stop_call,
            stop_res, wf_call, wf_res,
        ];
        let body: String = records.iter().map(|r| format!("{r}\n")).collect();
        std::fs::write(&path, body).unwrap();

        let expected = read(&records, &[]);
        let actual = read_parent(&path).unwrap();
        assert_eq!(actual.children.len(), expected.children.len());
        assert_eq!(
            actual.children["aquick-1f17"]
                .turn
                .as_ref()
                .map(|t| (t.working, t.timestamp)),
            expected.children["aquick-1f17"]
                .turn
                .as_ref()
                .map(|t| (t.working, t.timestamp))
        );
        assert_eq!(
            actual.background.running(10, 0, &Default::default()).len(),
            expected
                .background
                .running(10, 0, &Default::default())
                .len()
        );
        assert_eq!(
            actual.workflows.launches().count(),
            expected.workflows.launches().count()
        );
    }
}
