//! CDXC:AgentScreenDetection 2026-10-11 WHY:
//! The footer's "1 shell still running" says how many, never what. Claude's transcript names every background task twice: the launch (a `Bash`/`PowerShell` call whose result carries `toolUseResult.backgroundTaskId`, or a `Monitor` call whose result carries `toolUseResult.taskId`) and its end (a `<task-notification>` with that task id and a terminal status). Launched minus ended is what is still running. The footer's count stays the authority (a restarted Claude kills its shells without writing an end), so the roster is cut to the newest `count` launches.
//!
//! CDXC:AgentScreenDetection 2026-10-11 SEE-ALSO:
//! packages/gx-chat-core/src/extras/background_tasks.rs words the rows; apps/desktop/src/app/native_chat/working_strip.rs and apps/mobile/app/src/chat/native/cards/WorkingStrip.tsx draw them.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde_json::Value;

use crate::session_chat_terminal_activity::SessionChatBackgroundTask;

/// Longest command kept for the hover; the title line is cut far shorter by the renderers.
const MAX_COMMAND_CHARS: usize = 2_000;
/// A launch without a description is titled by its command's first line, cut to this.
const MAX_TITLE_CHARS: usize = 160;

/// `shell` or `monitor`. A name of its own, because serde takes a `&str` field for borrowed from
/// what it reads.
type Kind = &'static str;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Launch {
    #[serde(deserialize_with = "kept_kind")]
    kind: Kind,
    title: String,
    command: Option<String>,
    output_file: Option<String>,
    at: i64,
}

/// Background launches read off one parent transcript, kept in the fleet reader's incremental cache.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub(crate) struct ClaudeBackgroundLaunches {
    /// Shell and monitor calls waiting for their result, by tool-use id. A result removes the
    /// entry whether or not it backgrounded, so this only ever holds calls still in flight.
    pending: HashMap<String, Launch>,
    /// Tasks started and not yet ended, by Claude's task id.
    running: HashMap<String, Launch>,
    /// TaskStop calls waiting for their result, by tool-use id.
    stops: BTreeSet<String>,
}

fn kept_kind<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Kind, D::Error> {
    let kept = <String as serde::Deserialize>::deserialize(from)?;
    ["shell", "monitor"]
        .into_iter()
        .find(|kind| *kind == kept)
        .ok_or_else(|| serde::de::Error::custom("unknown kind of background task"))
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_string(),
    }
}

fn launch_of(block: &Value, at: i64) -> Option<Launch> {
    let kind = match block.get("name").and_then(Value::as_str)? {
        "Bash" | "PowerShell" => "shell",
        "Monitor" => "monitor",
        _ => return None,
    };
    let input = block.get("input")?;
    let command = input
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|command| !command.is_empty());
    let description = input
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|description| !description.is_empty());
    let title = description
        .map(|description| cut(description, MAX_TITLE_CHARS))
        .or_else(|| {
            command.and_then(|command| {
                command
                    .lines()
                    .next()
                    .map(|line| cut(line.trim(), MAX_TITLE_CHARS))
            })
        })?;
    Some(Launch {
        kind,
        title,
        command: command.map(|command| cut(command, MAX_COMMAND_CHARS)),
        output_file: None,
        at,
    })
}

fn output_file_from_text(text: &str) -> Option<String> {
    const MARKER: &str = "Output is being written to:";
    if let Some((_, rest)) = text.split_once(MARKER) {
        let candidate = rest
            .lines()
            .next()
            .unwrap_or_default()
            .trim()
            .trim_end_matches(['.', ',', ';', ')', '"', '\'']);
        if !candidate.is_empty() {
            return Some(candidate.to_string());
        }
    }
    if let Some((_, rest)) = text.split_once("<output-file>") {
        if let Some((path, _)) = rest.split_once("</output-file>") {
            let path = path.trim();
            if !path.is_empty() {
                return Some(path.to_string());
            }
        }
    }
    None
}

fn output_file_of(record: &Value, block: &Value) -> Option<String> {
    if let Some(path) = record
        .pointer("/toolUseResult/outputFile")
        .or_else(|| record.pointer("/toolUseResult/output_file"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        return Some(path.to_string());
    }
    if let Some(text) = block.get("content").and_then(Value::as_str) {
        if let Some(path) = output_file_from_text(text) {
            return Some(path);
        }
    }
    if let Some(parts) = block.get("content").and_then(Value::as_array) {
        for part in parts {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                if let Some(path) = output_file_from_text(text) {
                    return Some(path);
                }
            }
        }
    }
    None
}

/// The task a successful TaskStop result names (`toolUseResult.task_id`); a refused stop carries no
/// result object.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// Claude writes no `<task-notification>` for a background shell it ends with its own TaskStop tool: the successful result (`{"message": "Successfully stopped task: …", "task_id", "task_type": "local_bash"}`) is the only end the transcript records. Without it the shell stayed listed as running for hours and Stop background work found no process (56 of 57 unended shells in this computer's transcripts on 2026-11-29 had been stopped this way).
pub(crate) fn stopped_task(record: &Value) -> Option<&str> {
    record
        .pointer("/toolUseResult/task_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
}

/// The `<task-notification>` text of a `queued_command` attachment (`attachment` is the record's
/// `attachment` object), when Claude wrote it as a background task's hand-back.
///
/// CDXC:SessionDetails 2026-12-18 WHY:
/// GitHub #1831: a task that ends while Claude is mid-turn is folded into that turn, and the transcript records its end only as this attachment (no `user` row, and not always an `enqueue`). The chat's running list read ends only from user rows and enqueues, so a PowerShell command that failed after 15 hours stayed listed as running whenever the turn ended. Older Claude versions write `commandMode: "task-notification"` with no `origin`, so either marks it.
pub(crate) fn queued_task_notification(attachment: &Value) -> Option<&str> {
    if attachment.get("type").and_then(Value::as_str) != Some("queued_command") {
        return None;
    }
    let notice = attachment.pointer("/origin/kind").and_then(Value::as_str)
        == Some("task-notification")
        || attachment.get("commandMode").and_then(Value::as_str) == Some("task-notification");
    notice
        .then(|| attachment.get("prompt").and_then(Value::as_str))
        .flatten()
}

/// Commands the stop found no process for anywhere, by transcript: they ended without Claude
/// writing so, and are no longer listed as running.
///
/// CDXC:SessionDetails 2026-11-29 WHY:
/// A command can end with no end in the transcript (a command that ran past its time limit and was moved to the background, then ended, was seen with none), and the chat listed it as running until Claude restarted; Stop background work answered "couldn't find the background commands' processes" every time, so it could never be cleared. The listing cannot afford to look through every process's open files on each read, so the stop decides: a listed command that no process on this computer writes to has ended. Kept in memory only, so a gxserver restart lists it again until the next stop.
static ENDED: OnceLock<Mutex<HashMap<PathBuf, HashSet<String>>>> = OnceLock::new();
/// At most this many transcripts and commands per transcript are remembered.
const ENDED_TRANSCRIPTS: usize = 256;
const ENDED_PER_TRANSCRIPT: usize = 512;

fn ended_key(transcript: &Path) -> PathBuf {
    std::fs::canonicalize(transcript).unwrap_or_else(|_| transcript.to_path_buf())
}

/// Remembers that `ids` of `transcript` ended.
pub(crate) fn mark_ended(transcript: &Path, ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    let key = ended_key(transcript);
    let mut ended = ENDED
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if !ended.contains_key(&key) && ended.len() >= ENDED_TRANSCRIPTS {
        ended.clear();
    }
    let known = ended.entry(key).or_default();
    if known.len() + ids.len() > ENDED_PER_TRANSCRIPT {
        known.clear();
    }
    known.extend(ids.iter().cloned());
}

/// The commands of `transcript` the stop found ended.
pub(crate) fn ended_ids(transcript: &Path) -> HashSet<String> {
    let Some(ended) = ENDED.get() else {
        return HashSet::new();
    };
    ended
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(&ended_key(transcript))
        .cloned()
        .unwrap_or_default()
}

impl ClaudeBackgroundLaunches {
    /// Whether any shell/monitor/TaskStop call is still awaiting its `tool_result` record.
    pub(crate) fn has_pending(&self) -> bool {
        !self.pending.is_empty() || !self.stops.is_empty()
    }

    /// Reads one parent transcript record.
    pub(crate) fn observe(&mut self, record: &Value, at: i64) {
        // An old transcript's hook line; Ghostex's own process starts arrive through
        // `process_started` (hookless_activity/process_starts.rs).
        if crate::hookless_activity::claude_hook_line_start(record)
            .is_some_and(|source| source.new_process())
        {
            self.process_started();
            return;
        }
        let Some(blocks) = record.pointer("/message/content").and_then(Value::as_array) else {
            return;
        };
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    if block.get("name").and_then(Value::as_str) == Some("TaskStop") {
                        if let Some(id) = block.get("id").and_then(Value::as_str) {
                            self.stops.insert(id.to_string());
                        }
                        continue;
                    }
                    if let (Some(id), Some(launch)) = (
                        block.get("id").and_then(Value::as_str),
                        launch_of(block, at),
                    ) {
                        self.pending.insert(id.to_string(), launch);
                    }
                }
                Some("tool_result") => {
                    if block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .is_some_and(|id| self.stops.remove(id))
                    {
                        if let Some(task_id) = stopped_task(record) {
                            self.running.remove(task_id);
                        }
                        continue;
                    }
                    let Some(mut launch) = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .and_then(|id| self.pending.remove(id))
                    else {
                        continue;
                    };
                    let task_id = record
                        .pointer("/toolUseResult/backgroundTaskId")
                        .or_else(|| record.pointer("/toolUseResult/taskId"))
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty());
                    if let Some(task_id) = task_id {
                        launch.output_file = output_file_of(record, block);
                        self.running.insert(task_id.to_string(), launch);
                    }
                }
                _ => {}
            }
        }
    }

    /// A new or resumed Claude process starts with no shells: the old process's died with it.
    pub(crate) fn process_started(&mut self) {
        self.pending.clear();
        self.running.clear();
        self.stops.clear();
    }

    /// A `<task-notification>` with a terminal status ended this task.
    pub(crate) fn finish(&mut self, task_id: &str) {
        self.running.remove(task_id);
    }

    /// The newest `count` tasks started at or after `boundary`, oldest first.
    /// Leaves out the tasks in `ended`.
    pub(crate) fn running(
        &self,
        count: u64,
        boundary: i64,
        ended: &HashSet<String>,
    ) -> Vec<SessionChatBackgroundTask> {
        let mut tasks: Vec<_> = self
            .running
            .iter()
            .filter(|(id, launch)| launch.at >= boundary && !ended.contains(*id))
            .collect();
        tasks.sort_by(|a, b| b.1.at.cmp(&a.1.at).then_with(|| a.0.cmp(b.0)));
        tasks.truncate(usize::try_from(count).unwrap_or(usize::MAX));
        tasks.reverse();
        tasks
            .into_iter()
            .map(|(id, launch)| {
                SessionChatBackgroundTask {
                    id: id.clone(),
                    kind: launch.kind,
                    title: launch.title.clone(),
                    command: launch.command.clone(),
                    started_at: chrono::DateTime::from_timestamp_millis(launch.at)
                        .unwrap_or_default()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    // Read by the caller that knows the session, from inside the agent's own
                    // tasks folder only (session_details/background.rs).
                    latest_activity: None,
                    output_file: launch.output_file.clone(),
                }
            })
            .collect()
    }
}
