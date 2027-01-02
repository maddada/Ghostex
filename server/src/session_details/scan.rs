//! What a Claude session's transcript says it loaded, and the background commands it ran.
//!
//! CDXC:SessionDetails 2026-10-25 WHY:
//! Claude Code 2.1.x writes its context inputs into the transcript as `attachment` records: `deferred_tools_delta` (every tool, MCP ones named `mcp__<server>__<tool>`, plus `pendingMcpServers` / `failedMcpServers`), `mcp_instructions_delta` (servers by their real names), `instructions` and `nested_memory` (the CLAUDE.md / AGENTS.md files), `skill_listing` and `invoked_skills`. That is the live process's own record, so it is what the panel lists; nothing has to be started to read it. The deltas run on across a resume (a resumed process announces only what changed), and a compaction re-announces everything, so the sets reset at `compact_boundary` and nowhere else. Lines are tested for their markers before being parsed, so a long transcript's tail costs a substring search per line.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use crate::session_chat::{read_transcript_file_version, TranscriptFileVersion};
use crate::session_chat_fleet_transcript::timestamp;
use crate::transcript_incremental::{
    adaptive_buf_reader_capacity, read_bounded_jsonl_line, BoundedLine, PathSlots, TranscriptSeam,
};

/// Transcripts kept scanned in memory; the oldest goes first.
///
/// CDXC:SessionDetails 2026-12-28 WHY:
/// Previously 24; with 50-60 running Claude sessions (swept every 15s by night_cover and every
/// 60s by native release), pure LRU at 24 hit Belady's anomaly (0% hit rate) and re-read 150-500
/// MB unchanged transcripts from byte 0 on every pass (W130, Refs #2587). Per-path slots also
/// serialize concurrent readers so two sweeps never scan the same transcript from byte 0 at once.
const CACHED_TRANSCRIPTS: usize = 1024;
/// Finished background commands kept for the panel's fold.
const FINISHED_KEPT: usize = 20;
/// A record longer than this is skipped unparsed (Claude's own snapshots of the prompt can be big,
/// and none of them is a record this reader wants).
const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;
/// Longest background command kept for the hover.
const MAX_COMMAND_CHARS: usize = 2_000;
const MAX_TITLE_CHARS: usize = 160;

/// One memory file Claude loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MemoryFile {
    pub path: String,
    /// `User`, `Project`, `Local`, … as Claude names the file's scope.
    pub kind: String,
}

/// One background command the session started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BackgroundRun {
    pub id: String,
    /// `shell` or `monitor`.
    pub kind: &'static str,
    pub title: String,
    pub command: Option<String>,
    pub started_at_ms: i64,
    pub ended_at_ms: Option<i64>,
    /// `completed`, `failed`, `killed`, `stopped`, … from Claude's notification.
    pub status: Option<String>,
    /// Claude's one-line summary of how it ended.
    pub summary: Option<String>,
}

#[derive(Clone, Debug)]
struct Launch {
    kind: &'static str,
    title: String,
    command: Option<String>,
    at: i64,
}

/// Everything the panel reads from the transcript.
#[derive(Clone, Debug, Default)]
pub(super) struct TranscriptFacts {
    /// The MCP tools Claude announced and did not withdraw, by the server key in their names.
    pub mcp_tools: BTreeMap<String, BTreeSet<String>>,
    /// Servers' real names (`claude.ai Claude Docs`), by their key (`claude_ai_Claude_Docs`).
    pub mcp_names: BTreeMap<String, String>,
    /// Servers still connecting, and servers that failed, by key.
    pub mcp_pending: BTreeSet<String>,
    pub mcp_failed: BTreeSet<String>,
    /// The last `instructions` set, then the nested files loaded after it.
    pub memory_files: Vec<MemoryFile>,
    /// Every skill Claude listed to the model, with its description.
    pub skills: BTreeMap<String, String>,
    /// Skills the session used, in the order it first used them.
    pub invoked_skills: Vec<String>,
    /// The conversation has a message, so Claude can resume it.
    ///
    /// CDXC:SessionDetails 2026-10-25 WHY:
    /// Claude Code writes a conversation only with its first message (until then the transcript is missing or holds just start-up records such as hook results), and `claude --resume <id>` before that ends with "No conversation found with session ID: <id>". The panel showed that as "Couldn't count: Claude Code stopped before it counted the context" on every session opened before its first message, and kept it for the failed-retry wait after the message arrived (seen on a new session in the home folder, 2026-10-25). The breakdown is not asked for until this is true.
    pub conversation_started: bool,
    /// Background commands by Claude's task id, and the order they started in.
    background: HashMap<String, BackgroundRun>,
    background_order: Vec<String>,
    pending_launches: HashMap<String, Launch>,
    /// Subagents started with `run_in_background` whose task notification has not arrived, by
    /// Claude's agent id, and the `Agent`/`Task` calls that asked for one and have no result yet.
    /// Kept apart from `background` so the panel's Background tasks list is unchanged.
    running_agents: HashSet<String>,
    pending_agent_launches: HashSet<String>,
    /// TaskStop calls waiting for their result: a stopped shell gets no task notification
    /// (CDXC:SessionDetails 2026-11-29 at `stopped_task` in session_chat_claude_background.rs).
    pending_stops: HashSet<String>,
    /// The timers the chat set for itself.
    timers: super::timers::Timers,
    last_at: i64,
    /// How far the process starts Ghostex recorded for this conversation are applied.
    starts: crate::hookless_activity::ProcessStartCursor,
}

impl TranscriptFacts {
    /// A background command, monitor or subagent the session started is still running, leaving out
    /// the commands in `ended` (ones Stop background work found no process for,
    /// `session_chat_claude_background::ended_ids`).
    ///
    /// CDXC:SessionSleep 2026-11-27 DECISION: Coordinator follow-up: "a Native chat must never be released while Claude subagents started with run_in_background (or background Bash/Monitor) are still running". A background subagent's result says `isAsync`/`async_launched` with its `agentId`, and its end is the `<task-notification>` naming that id, like a background shell's.
    pub(super) fn has_running_background_except(&self, ended: &HashSet<String>) -> bool {
        !self.running_agents.is_empty()
            || !self.pending_agent_launches.is_empty()
            || self
                .background
                .values()
                .any(|run| run.ended_at_ms.is_none() && !ended.contains(&run.id))
    }

    /// A timer the chat set for itself is still to fire.
    pub(super) fn has_timer_ahead(&self, now_ms: i64) -> bool {
        self.timers.any_ahead(now_ms)
    }

    /// Finished background commands, newest first.
    pub(super) fn finished_background(&self) -> Vec<BackgroundRun> {
        let mut finished: Vec<BackgroundRun> = self
            .background
            .values()
            .filter(|run| run.ended_at_ms.is_some())
            .cloned()
            .collect();
        finished.sort_by(|a, b| {
            b.ended_at_ms
                .cmp(&a.ended_at_ms)
                .then_with(|| a.id.cmp(&b.id))
        });
        finished.truncate(FINISHED_KEPT);
        finished
    }
}

/// The key Claude puts in an MCP tool's name for server `name`: every character other than an
/// ASCII letter, digit, `_` or `-` becomes `_`.
pub(super) fn mcp_server_key(name: &str) -> String {
    name.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '-') {
                character
            } else {
                '_'
            }
        })
        .collect()
}

fn mcp_tool_parts(name: &str) -> Option<(&str, &str)> {
    let rest = name.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then_some((server, tool))
}

fn strings(value: Option<&Value>) -> impl Iterator<Item = &str> {
    value
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(Value::as_str)
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_string(),
    }
}

fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    text.split_once(&format!("<{name}>"))?
        .1
        .split_once(&format!("</{name}>"))
        .map(|(value, _)| value.trim())
}

fn terminal_status(status: &str) -> bool {
    matches!(
        status,
        "completed" | "failed" | "killed" | "stopped" | "cancelled" | "canceled"
    )
}

/// The skill names of one `skill_listing`: its `names`, else its `- name: description` lines.
fn listed_skills(attachment: &Value) -> Vec<(String, String)> {
    let content = attachment
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut described: HashMap<&str, &str> = HashMap::new();
    for line in content.lines() {
        if let Some((name, description)) = line
            .strip_prefix("- ")
            .and_then(|line| line.split_once(": "))
        {
            described.insert(name.trim(), description.trim());
        }
    }
    let names: Vec<&str> = strings(attachment.get("names")).collect();
    if names.is_empty() {
        return described
            .into_iter()
            .map(|(name, description)| (name.to_string(), description.to_string()))
            .collect();
    }
    names
        .into_iter()
        .map(|name| {
            (
                name.to_string(),
                described.get(name).copied().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

impl TranscriptFacts {
    fn reset_context(&mut self) {
        self.mcp_tools.clear();
        self.mcp_names.clear();
        self.mcp_pending.clear();
        self.mcp_failed.clear();
        self.memory_files.clear();
        self.skills.clear();
    }

    fn note_server_names(&mut self, names: impl Iterator<Item = String>) -> BTreeSet<String> {
        let mut keys = BTreeSet::new();
        for name in names {
            let key = mcp_server_key(&name);
            self.mcp_names.insert(key.clone(), name);
            keys.insert(key);
        }
        keys
    }

    fn observe_attachment(&mut self, attachment: &Value) {
        match attachment.get("type").and_then(Value::as_str) {
            Some("deferred_tools_delta") => {
                for name in strings(attachment.get("addedNames"))
                    .chain(strings(attachment.get("readdedNames")))
                {
                    if let Some((server, tool)) = mcp_tool_parts(name) {
                        self.mcp_tools
                            .entry(server.to_string())
                            .or_default()
                            .insert(tool.to_string());
                    }
                }
                for name in strings(attachment.get("removedNames")) {
                    if let Some((server, tool)) = mcp_tool_parts(name) {
                        if let Some(tools) = self.mcp_tools.get_mut(server) {
                            tools.remove(tool);
                            if tools.is_empty() {
                                self.mcp_tools.remove(server);
                            }
                        }
                    }
                }
                // Each delta restates who is still connecting and who failed.
                if attachment.get("pendingMcpServers").is_some() {
                    self.mcp_pending = self.note_server_names(
                        strings(attachment.get("pendingMcpServers")).map(str::to_string),
                    );
                }
                if attachment.get("failedMcpServers").is_some() {
                    self.mcp_failed = self.note_server_names(
                        strings(attachment.get("failedMcpServers")).map(str::to_string),
                    );
                }
                for key in self.mcp_tools.keys() {
                    self.mcp_pending.remove(key);
                }
            }
            Some("mcp_instructions_delta") => {
                self.note_server_names(strings(attachment.get("addedNames")).map(str::to_string));
            }
            Some("instructions") => {
                self.memory_files = attachment
                    .get("files")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|file| {
                        Some(MemoryFile {
                            path: file.get("path")?.as_str()?.to_string(),
                            kind: file
                                .get("type")
                                .and_then(Value::as_str)
                                .unwrap_or("Project")
                                .to_string(),
                        })
                    })
                    .collect();
            }
            Some("nested_memory") => {
                let Some(path) = attachment.get("path").and_then(Value::as_str) else {
                    return;
                };
                if self.memory_files.iter().any(|file| file.path == path) {
                    return;
                }
                self.memory_files.push(MemoryFile {
                    path: path.to_string(),
                    kind: attachment
                        .pointer("/content/type")
                        .and_then(Value::as_str)
                        .unwrap_or("Project")
                        .to_string(),
                });
            }
            Some("skill_listing") => {
                if attachment.get("isInitial") == Some(&Value::Bool(true)) {
                    self.skills.clear();
                }
                for (name, description) in listed_skills(attachment) {
                    self.skills.insert(name, description);
                }
            }
            Some("invoked_skills") => {
                for skill in attachment
                    .get("skills")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                {
                    if let Some(name) = skill.get("name").and_then(Value::as_str) {
                        if !self.invoked_skills.iter().any(|known| known == name) {
                            self.invoked_skills.push(name.to_string());
                        }
                    }
                }
            }
            Some("queued_command") => {
                if let Some(prompt) =
                    crate::session_chat_claude_background::queued_task_notification(attachment)
                {
                    self.notifications(prompt);
                }
            }
            _ => {}
        }
    }

    fn notifications(&mut self, content: &str) {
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
            if !terminal_status(status) {
                continue;
            }
            self.running_agents.remove(id);
            if let Some(run) = self.background.get_mut(id) {
                if run.ended_at_ms.is_none() {
                    run.ended_at_ms = Some(self.last_at);
                }
                run.status = Some(status.to_string());
                run.summary = tag(body, "summary").map(str::to_string);
            }
        }
    }

    fn observe_launches(&mut self, record: &Value) {
        let Some(blocks) = record.pointer("/message/content").and_then(Value::as_array) else {
            return;
        };
        if let Some(result) = record.get("toolUseResult") {
            self.timers.result(result, self.last_at);
        }
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => {
                    if let Some(name) = block.get("name").and_then(Value::as_str) {
                        self.timers.call(name, block.get("input"), self.last_at);
                    }
                    if block.get("name").and_then(Value::as_str) == Some("TaskStop") {
                        if let Some(id) = block.get("id").and_then(Value::as_str) {
                            self.pending_stops.insert(id.to_string());
                        }
                        continue;
                    }
                    if matches!(
                        block.get("name").and_then(Value::as_str),
                        Some("Agent" | "Task")
                    ) {
                        let background =
                            block.pointer("/input/run_in_background") == Some(&Value::Bool(true));
                        if let (true, Some(id)) =
                            (background, block.get("id").and_then(Value::as_str))
                        {
                            self.pending_agent_launches.insert(id.to_string());
                        }
                        continue;
                    }
                    let kind = match block.get("name").and_then(Value::as_str) {
                        Some("Bash" | "PowerShell") => "shell",
                        Some("Monitor") => "monitor",
                        _ => continue,
                    };
                    let Some(id) = block.get("id").and_then(Value::as_str) else {
                        continue;
                    };
                    let input = block.get("input");
                    let command = input
                        .and_then(|input| input.get("command"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|command| !command.is_empty());
                    let title = input
                        .and_then(|input| input.get("description"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|description| !description.is_empty())
                        .map(|description| cut(description, MAX_TITLE_CHARS))
                        .or_else(|| {
                            command.and_then(|command| {
                                command
                                    .lines()
                                    .next()
                                    .map(|line| cut(line.trim(), MAX_TITLE_CHARS))
                            })
                        });
                    let Some(title) = title else {
                        continue;
                    };
                    self.pending_launches.insert(
                        id.to_string(),
                        Launch {
                            kind,
                            title,
                            command: command.map(|command| cut(command, MAX_COMMAND_CHARS)),
                            at: self.last_at,
                        },
                    );
                }
                Some("tool_result") => {
                    if let Some(id) = block.get("tool_use_id").and_then(Value::as_str) {
                        if self.pending_stops.remove(id) {
                            if let Some(run) =
                                crate::session_chat_claude_background::stopped_task(record)
                                    .and_then(|task| self.background.get_mut(task))
                                    .filter(|run| run.ended_at_ms.is_none())
                            {
                                run.ended_at_ms = Some(self.last_at);
                                run.status = Some("stopped".to_string());
                            }
                            continue;
                        }
                        if self.pending_agent_launches.remove(id) {
                            let launched = record.pointer("/toolUseResult/isAsync")
                                == Some(&Value::Bool(true))
                                || record
                                    .pointer("/toolUseResult/status")
                                    .and_then(Value::as_str)
                                    == Some("async_launched");
                            let agent_id = record
                                .pointer("/toolUseResult/agentId")
                                .and_then(Value::as_str)
                                .filter(|id| !id.is_empty());
                            if let (true, Some(agent_id)) = (launched, agent_id) {
                                self.running_agents.insert(agent_id.to_string());
                            }
                            continue;
                        }
                    }
                    let Some(launch) = block
                        .get("tool_use_id")
                        .and_then(Value::as_str)
                        .and_then(|id| self.pending_launches.remove(id))
                    else {
                        continue;
                    };
                    let task_id = record
                        .pointer("/toolUseResult/backgroundTaskId")
                        .or_else(|| record.pointer("/toolUseResult/taskId"))
                        .and_then(Value::as_str)
                        .filter(|id| !id.is_empty());
                    if let Some(task_id) = task_id {
                        if !self.background.contains_key(task_id) {
                            self.background_order.push(task_id.to_string());
                        }
                        self.background.insert(
                            task_id.to_string(),
                            BackgroundRun {
                                id: task_id.to_string(),
                                kind: launch.kind,
                                title: launch.title,
                                command: launch.command,
                                started_at_ms: launch.at,
                                ended_at_ms: None,
                                status: None,
                                summary: None,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
    }

    /// A new or resumed Claude process starts with no shells: the old process's died with it.
    fn forget_unfinished_background(&mut self) {
        self.pending_launches.clear();
        self.pending_agent_launches.clear();
        self.running_agents.clear();
        self.pending_stops.clear();
        let unfinished: Vec<String> = self
            .background
            .iter()
            .filter(|(_, run)| run.ended_at_ms.is_none())
            .map(|(id, _)| id.clone())
            .collect();
        for id in unfinished {
            self.background.remove(&id);
            self.background_order.retain(|known| *known != id);
        }
    }

    fn trim_background(&mut self) {
        // Ended commands beyond what the fold shows are dropped, oldest first.
        let mut ended: Vec<(i64, String)> = self
            .background
            .values()
            .filter_map(|run| run.ended_at_ms.map(|at| (at, run.id.clone())))
            .collect();
        if ended.len() <= FINISHED_KEPT * 2 {
            return;
        }
        ended.sort();
        for (_, id) in ended.iter().take(ended.len() - FINISHED_KEPT) {
            self.background.remove(id);
            self.background_order.retain(|known| known != id);
        }
    }

    /// Applies the recorded process starts due by `upto` (hookless_activity/process_starts.rs).
    fn apply_process_starts(
        &mut self,
        starts: &[crate::hookless_activity::ClaudeProcessStart],
        upto: i64,
    ) {
        for start in self.starts.due(starts, upto) {
            if start.source.new_process() {
                self.forget_unfinished_background();
            }
        }
    }

    fn observe(&mut self, line: &[u8], starts: &[crate::hookless_activity::ClaudeProcessStart]) {
        // Cheap marker tests first: most records are messages this reader skips.
        let text = String::from_utf8_lossy(line);
        if !self.conversation_started
            && (text.contains("\"type\":\"user\"") || text.contains("\"type\":\"assistant\""))
        {
            self.conversation_started = serde_json::from_slice::<Value>(line).is_ok_and(|record| {
                matches!(
                    record.get("type").and_then(Value::as_str),
                    Some("user" | "assistant")
                )
            });
        }
        let wanted = [
            "\"attachment\"",
            "compact_boundary",
            "run_in_background",
            "\"Monitor\"",
            "backgroundTaskId",
            "\"taskId\"",
            "async_launched",
            "\"isAsync\"",
            "<task-notification>",
            "\"TaskStop\"",
            "\"task_id\"",
        ];
        let timers = super::timers::MARKERS
            .iter()
            .chain(&super::timers::RESULT_MARKERS);
        if !wanted
            .iter()
            .chain(timers)
            .any(|marker| text.contains(marker))
        {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if let Some(at) = timestamp(&record) {
            self.apply_process_starts(starts, at);
            self.last_at = at;
        }
        match record.get("type").and_then(Value::as_str) {
            Some("attachment") => {
                let Some(attachment) = record.get("attachment") else {
                    return;
                };
                // An old transcript's hook line for the same start.
                if crate::hookless_activity::claude_hook_line_start(&record)
                    .is_some_and(|source| source.new_process())
                {
                    self.forget_unfinished_background();
                }
                self.observe_attachment(attachment);
            }
            Some("system")
                if record.get("subtype").and_then(Value::as_str) == Some("compact_boundary") =>
            {
                self.reset_context();
            }
            Some("assistant") | Some("user") => {
                self.observe_launches(&record);
                if record.get("type").and_then(Value::as_str) == Some("user")
                    && record.pointer("/origin/kind").and_then(Value::as_str)
                        == Some("task-notification")
                {
                    if let Some(content) =
                        record.pointer("/message/content").and_then(Value::as_str)
                    {
                        self.notifications(content);
                    }
                    for block in record
                        .pointer("/message/content")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        if let Some(text) = block.get("text").and_then(Value::as_str) {
                            self.notifications(text);
                        }
                    }
                }
            }
            Some("queue-operation")
                if record.get("operation").and_then(Value::as_str) == Some("enqueue") =>
            {
                if let Some(content) = record.get("content").and_then(Value::as_str) {
                    self.notifications(content);
                }
            }
            _ => {}
        }
        self.trim_background();
    }
}

#[derive(Clone)]
struct CacheEntry {
    version: TranscriptFileVersion,
    consumed_to: u64,
    seam: TranscriptSeam,
    applied_starts: Vec<crate::hookless_activity::ClaudeProcessStart>,
    facts: Arc<TranscriptFacts>,
}

type ScanSlot = Arc<Mutex<Option<CacheEntry>>>;

fn scan_slot(path: &Path) -> ScanSlot {
    static SLOTS: OnceLock<Mutex<PathSlots<Option<CacheEntry>>>> = OnceLock::new();
    SLOTS
        .get_or_init(|| Mutex::new(PathSlots::new(CACHED_TRANSCRIPTS)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .slot(path)
}

/// The facts of the Claude transcript at `path`, reading only what was appended since the last call.
/// Blocking.
pub(super) fn scan_claude_transcript(path: &Path) -> std::io::Result<Arc<TranscriptFacts>> {
    let slot = scan_slot(path);
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let version = read_transcript_file_version(path)?;
    let starts = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .map(crate::hookless_activity::read_claude_process_starts)
        .unwrap_or_default();
    if let Some(entry) = guard.as_ref() {
        if entry.version == version && entry.applied_starts == starts {
            return Ok(Arc::clone(&entry.facts));
        }
    }
    let mut file = File::open(path)?;
    let can_resume = guard.as_ref().is_some_and(|entry| {
        entry.version.identity == version.identity
            && entry.consumed_to <= version.size
            && entry.seam.matches(&file, entry.consumed_to)
    });
    let mut entry = if can_resume {
        guard.as_ref().expect("checked above").clone()
    } else {
        CacheEntry {
            version: version.clone(),
            consumed_to: 0,
            seam: TranscriptSeam::default(),
            applied_starts: Vec::new(),
            facts: Arc::new(TranscriptFacts::default()),
        }
    };
    if entry.consumed_to < version.size {
        let remaining = version.size - entry.consumed_to;
        file.seek(SeekFrom::Start(entry.consumed_to))?;
        let mut reader = BufReader::with_capacity(
            adaptive_buf_reader_capacity(remaining),
            file.by_ref().take(remaining),
        );
        let facts = Arc::make_mut(&mut entry.facts);
        let mut line = Vec::new();
        loop {
            match read_bounded_jsonl_line(&mut reader, &mut line, MAX_RECORD_BYTES)? {
                BoundedLine::Eof => {
                    // An unterminated last line is still being written; it is read next time.
                    break;
                }
                BoundedLine::Line { bytes_read } => {
                    facts.observe(&line, &starts);
                    entry.consumed_to += bytes_read;
                }
                BoundedLine::Oversized { bytes_read } => {
                    entry.consumed_to += bytes_read;
                }
            }
        }
        entry.seam = TranscriptSeam::capture(&file, entry.consumed_to)?;
    }
    if entry.applied_starts != starts || !can_resume {
        // Starts after the newest record: the process has written nothing since.
        Arc::make_mut(&mut entry.facts).apply_process_starts(&starts, i64::MAX);
        entry.applied_starts = starts;
    }
    entry.version = version;
    let facts = Arc::clone(&entry.facts);
    *guard = Some(entry);
    Ok(facts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hookless_activity::{ClaudeProcessStart, ClaudeStartSource};

    fn launch(second: u32, id: &str, task: &str) -> [String; 2] {
        [
            format!(
                r#"{{"type":"assistant","timestamp":"2026-11-02T10:00:{second:02}.000Z","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"sleep 600","description":"{task}","run_in_background":true}}}}]}}}}"#
            ),
            format!(
                r#"{{"type":"user","timestamp":"2026-11-02T10:00:{:02}.000Z","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}"}}]}},"toolUseResult":{{"backgroundTaskId":"{task}"}}}}"#,
                second + 1
            ),
        ]
    }

    fn unfinished(lines: &[String], starts: &[ClaudeProcessStart]) -> Vec<String> {
        let mut facts = TranscriptFacts::default();
        for line in lines {
            facts.observe(line.as_bytes(), starts);
        }
        facts.apply_process_starts(starts, i64::MAX);
        let mut ids: Vec<String> = facts
            .background
            .values()
            .filter(|run| run.ended_at_ms.is_none())
            .map(|run| run.id.clone())
            .collect();
        ids.sort();
        ids
    }

    #[test]
    fn a_recorded_process_start_forgets_the_old_processes_shells() {
        let lines: Vec<String> = launch(1, "toolu_a", "old")
            .into_iter()
            .chain(launch(20, "toolu_b", "new"))
            .collect();
        assert_eq!(unfinished(&lines, &[]), vec!["new", "old"]);
        let resumed = ClaudeProcessStart {
            at: crate::session_chat_fleet_transcript::parse_time("2026-11-02T10:00:10.000Z")
                .unwrap(),
            source: ClaudeStartSource::Resume,
        };
        assert_eq!(unfinished(&lines, &[resumed]), vec!["new"]);
        let cleared = ClaudeProcessStart {
            source: ClaudeStartSource::Clear,
            ..resumed
        };
        assert_eq!(unfinished(&lines, &[cleared]), vec!["new", "old"]);
    }

    fn bump_mtime(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    }

    #[test]
    fn scan_claude_transcript_caches_over_24_sessions_without_eviction() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut paths = Vec::new();
        let mut first_arcs = Vec::new();
        for idx in 0..40usize {
            let path = dir.path().join(format!("claude-{idx:02}.jsonl"));
            let line = format!(
                "{{\"type\":\"attachment\",\"attachment\":{{\"type\":\"skill_listing\",\"isInitial\":true,\"names\":[\"skill-{idx}\"]}}}}\n"
            );
            std::fs::write(&path, line).unwrap();
            let facts = scan_claude_transcript(&path).expect("initial scan");
            assert!(facts.skills.contains_key(&format!("skill-{idx}")));
            first_arcs.push(facts);
            paths.push(path);
        }
        // Re-scanning all 40 unchanged transcripts must hit the Arc fast path for every single
        // one (proving zero LRU eviction and zero file opens/reads).
        for (idx, path) in paths.iter().enumerate() {
            let again = scan_claude_transcript(path).expect("cached scan");
            assert!(
                Arc::ptr_eq(&first_arcs[idx], &again),
                "transcript {idx} was evicted or re-read while unchanged"
            );
        }
    }

    #[test]
    fn scan_claude_transcript_handles_append_partial_utf8_compaction_rewrite_swap_rewind_and_oversized(
    ) {
        use std::io::Write;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("lifecycle.jsonl");

        let mcp_add = "{\"type\":\"attachment\",\"attachment\":{\"type\":\"deferred_tools_delta\",\"addedNames\":[\"mcp__srv__tool_a\"]}}\n";
        std::fs::write(&path, mcp_add).unwrap();
        bump_mtime(&path, 1_798_400_000);
        let f1 = scan_claude_transcript(&path).unwrap();
        assert!(f1
            .mcp_tools
            .get("srv")
            .is_some_and(|tools| tools.contains("tool_a")));

        // 1. Same-size mtime bump with identical bytes keeps cached Arc without re-parsing.
        bump_mtime(&path, 1_798_400_010);
        let f1_bumped = scan_claude_transcript(&path).unwrap();
        assert!(Arc::ptr_eq(&f1, &f1_bumped));

        // 2. Partial UTF-8 line write followed by completion.
        let skill_line = "{\"type\":\"attachment\",\"attachment\":{\"type\":\"skill_listing\",\"names\":[\"日本語スキル\"]}}\n";
        let split_at = skill_line.find('日').unwrap() + 1;
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(&skill_line.as_bytes()[..split_at]).unwrap();
        }
        bump_mtime(&path, 1_798_400_020);
        let f_partial = scan_claude_transcript(&path).unwrap();
        assert!(!f_partial.skills.contains_key("日本語スキル"));
        // Unchanged partial file hits fast path with zero re-reads.
        let f_partial_again = scan_claude_transcript(&path).unwrap();
        assert!(Arc::ptr_eq(&f_partial, &f_partial_again));
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(&skill_line.as_bytes()[split_at..]).unwrap();
        }
        bump_mtime(&path, 1_798_400_030);
        let f_completed = scan_claude_transcript(&path).unwrap();
        assert!(f_completed.skills.contains_key("日本語スキル"));

        // 3. Compaction (`compact_boundary`) resets context, then new attachment repopulates it.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(b"{\"type\":\"system\",\"subtype\":\"compact_boundary\"}\n")
                .unwrap();
            f.write_all(b"{\"type\":\"attachment\",\"attachment\":{\"type\":\"deferred_tools_delta\",\"addedNames\":[\"mcp__srv__after_compact\"]}}\n")
                .unwrap();
        }
        bump_mtime(&path, 1_798_400_040);
        let f_compacted = scan_claude_transcript(&path).unwrap();
        assert!(!f_compacted.skills.contains_key("日本語スキル"));
        assert!(!f_compacted
            .mcp_tools
            .get("srv")
            .is_some_and(|tools| tools.contains("tool_a")));
        assert!(f_compacted
            .mcp_tools
            .get("srv")
            .is_some_and(|tools| tools.contains("after_compact")));

        // 4. Oversized (>16 MiB) line is skipped cleanly and subsequent lines still parse.
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .unwrap();
            f.write_all(b"{\"type\":\"file-history-snapshot\",\"blob\":\"")
                .unwrap();
            let block = vec![b'Q'; 64 * 1024];
            for _ in 0..260 {
                f.write_all(&block).unwrap();
            }
            f.write_all(b"\"}\n").unwrap();
            f.write_all(b"{\"type\":\"attachment\",\"attachment\":{\"type\":\"skill_listing\",\"names\":[\"after_huge\"]}}\n")
                .unwrap();
        }
        bump_mtime(&path, 1_798_400_050);
        let f_after_huge = scan_claude_transcript(&path).unwrap();
        assert!(f_after_huge.skills.contains_key("after_huge"));

        // 5. Rewind (shrink / truncated rewrite).
        let shrunk = "{\"type\":\"attachment\",\"attachment\":{\"type\":\"skill_listing\",\"names\":[\"rewound_only\"]}}\n";
        std::fs::write(&path, shrunk).unwrap();
        bump_mtime(&path, 1_798_400_060);
        let f_rewound = scan_claude_transcript(&path).unwrap();
        assert!(f_rewound.skills.contains_key("rewound_only"));
        assert!(!f_rewound.skills.contains_key("after_huge"));
        assert!(f_rewound.mcp_tools.is_empty());

        // 6. Same-size in-place rewrite detected by seam check.
        let rewritten = "{\"type\":\"attachment\",\"attachment\":{\"type\":\"skill_listing\",\"names\":[\"in_place_new\"]}}\n";
        assert_eq!(rewritten.len(), shrunk.len());
        std::fs::write(&path, rewritten).unwrap();
        bump_mtime(&path, 1_798_400_070);
        let f_rewritten = scan_claude_transcript(&path).unwrap();
        assert!(f_rewritten.skills.contains_key("in_place_new"));
        assert!(!f_rewritten.skills.contains_key("rewound_only"));

        // 7. Atomic file swap (inode replacement) even with equal size & mtime.
        let swapped = "{\"type\":\"attachment\",\"attachment\":{\"type\":\"skill_listing\",\"names\":[\"atomic_swapp\"]}}\n";
        assert_eq!(swapped.len(), rewritten.len());
        let tmp = dir.path().join("swap.tmp");
        std::fs::write(&tmp, swapped).unwrap();
        bump_mtime(&tmp, 1_798_400_070);
        std::fs::rename(&tmp, &path).unwrap();
        let f_swapped = scan_claude_transcript(&path).unwrap();
        assert!(f_swapped.skills.contains_key("atomic_swapp"));
        assert!(!f_swapped.skills.contains_key("in_place_new"));
    }
}
