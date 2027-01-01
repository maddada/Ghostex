//! A Codex session's own sections: the MCP servers it loads, the AGENTS.md files it loaded, and the
//! background terminals it started. Its account email is read with the rest of Environment.
//!
//! CDXC:SessionDetails 2026-10-25 WHY:
//! Codex 0.164 writes no list of the MCP servers a session started (its rollout's tool records hold only part of them in code mode), so Connectors asks Codex itself with `codex mcp list --json`, the read-only answer of the servers a session in that folder with that CODEX_HOME loads (its plugins' servers included), next to the Ghostex Connectors workspace every Codex launch gets. The rollout's `world_state` record carries `agents_md` (`directory` and the loaded text: the global AGENTS.md, then `--- project-doc ---` and the project's), which names the files. Background terminals are `exec_command` calls whose answer carries a `session_id` and no exit code, and they end in a `CommandExecution` item with that `process_id` (tested 2026-10-25 on Codex 0.164 in code mode, where `update_plan` is not offered, so Codex sessions have no task list). Codex has no way to be asked to stop one, so the rows have no stop button.

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::server::AppState;
use crate::session_chat::{read_transcript_file_version, TranscriptFileVersion};
use crate::session_chat_fleet_transcript::timestamp;
use crate::transcript_incremental::{
    adaptive_buf_reader_capacity, read_bounded_jsonl_line, BoundedLine, PathSlots, TranscriptSeam,
};

use super::async_cache::AsyncSectionCache;

/// Rollouts kept scanned in memory.
///
/// CDXC:SessionDetails 2026-12-28 WHY:
/// Previously 16; raised to 512 with per-path slots, head+tail seam verification, and bounded
/// 256 KiB reading so >16 Codex sessions never thrash LRU and re-read unchanged rollouts from
/// byte 0 (W130, Refs #2864). `agents_md` keeps only the booleans `memory_files` inspects rather
/// than the raw AGENTS.md text so 512 entries stay tiny in RAM.
const CACHED_ROLLOUTS: usize = 512;
/// A record longer than this is skipped unparsed (command output can be large).
const MAX_RECORD_BYTES: usize = 8 * 1024 * 1024;
/// Finished background terminals kept for the panel's fold.
const FINISHED_KEPT: usize = 20;
/// Cap on early-completed `CommandExecution` ids held while an `exec` call is still pending.
const EARLY_COMPLETED_CAP: usize = 64;
const MAX_TITLE_CHARS: usize = 160;
/// How long `codex mcp list` may take, and how long its answer is reused.
const MCP_LIST_TIMEOUT: Duration = Duration::from_secs(6);
const MCP_LIST_SYNC_WAIT: Duration = Duration::from_secs(3);
const MCP_LIST_FRESH_FOR: Duration = Duration::from_secs(5 * 60);
/// What Codex puts between the global AGENTS.md and the project's in the text it loads.
const PROJECT_DOC_SEPARATOR: &str = "--- project-doc ---";
/// The MCP server Ghostex Connectors adds to every Codex launch (connectors/agent/launch.rs).
const CONNECTORS_SERVER: &str = "ghostex-connectors";

#[derive(Clone, Debug)]
struct Run {
    id: String,
    title: String,
    started_at_ms: i64,
    ended_at_ms: Option<i64>,
    status: Option<String>,
    latest_activity: Option<String>,
}

#[derive(Clone, Debug)]
struct PendingExec {
    commands: Vec<String>,
    started_at_ms: i64,
    prints_session_id: bool,
}

#[derive(Clone, Debug)]
struct EarlyCompleted {
    ended_at_ms: i64,
    status: String,
    title: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct RolloutFacts {
    /// `(directory, has_global, has_project)` of the last `agents_md` Codex recorded.
    agents_md: Option<(Option<String>, bool, bool)>,
    /// Last merged `world_state.state.command_sessions` snapshot (replaced on `full: true`,
    /// RFC 7386 merge-patched otherwise). Kept across `session_meta` because Codex carries its
    /// world-state baseline over a resume.
    command_sessions_state: Value,
    saw_command_sessions: bool,
    /// The commands of `exec` calls still waiting for their answer, by call id.
    pending: HashMap<String, PendingExec>,
    /// Commands whose `CommandExecution` end arrived while an `exec` call was still pending.
    early_completed: HashMap<String, EarlyCompleted>,
    /// Unmatched commands from the most recent `exec` call, for `world_state.command_sessions`
    /// fallback titles only when exactly one command and one unseen session are unmatched.
    recent_exec_commands: Vec<String>,
    running: Vec<Run>,
    finished: Vec<Run>,
    last_at: i64,
}

impl RolloutFacts {
    /// A command Codex left running in the background is still running.
    pub(super) fn has_running_background(&self) -> bool {
        !self.running.is_empty()
    }
}

fn cut(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((end, _)) => format!("{}\u{2026}", text[..end].trim_end()),
        None => text.to_string(),
    }
}

/// The string literal at the start of `text` (`"…"`, `'…'` or `` `…` ``), unescaped.
fn string_literal(text: &str) -> Option<String> {
    let quote = text
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\'' | '`'))?;
    let mut out = String::new();
    let mut chars = text[1..].chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next()? {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                other => out.push(other),
            },
            c if c == quote => return Some(out),
            c => out.push(c),
        }
    }
    None
}

/// The commands of the `tools.exec_command(…)` calls in a code-mode `exec` script, in order: the
/// string argument, or the `cmd` of the object argument.
fn exec_commands(script: &str) -> Vec<String> {
    let mut commands = Vec::new();
    for (at, _) in script.match_indices("exec_command(") {
        let rest = script[at + "exec_command(".len()..].trim_start();
        let command = if rest.starts_with(['"', '\'', '`']) {
            string_literal(rest)
        } else {
            let window: String = rest.chars().take(600).collect();
            window.find("cmd").and_then(|key| {
                let after = window[key + 3..]
                    .trim_start_matches(['"', '\''])
                    .trim_start();
                string_literal(after.strip_prefix(':')?.trim_start())
            })
        };
        if let Some(command) = command.map(|command| command.trim().to_string()) {
            if !command.is_empty() {
                commands.push(command);
            }
        }
    }
    commands
}

fn session_id_from_value(value: Option<&Value>) -> Option<String> {
    let value = value?;
    if let Some(id) = value.as_i64() {
        return (id >= 0).then(|| id.to_string());
    }
    value
        .as_str()
        .map(str::trim)
        .filter(|id| is_bare_session_id(id))
        .map(str::to_string)
}

fn is_bare_session_id(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(|byte| byte.is_ascii_digit())
        && text.parse::<i64>().is_ok_and(|id| id >= 0)
}

/// Whether `script` accesses `.session_id` in JavaScript code outside string literals and comments
/// (including inside `${...}` template expressions), so bare numeric output like `text(r.session_id)`
/// is recognized without tripping on commands that merely mention `session_id` in a shell/SQL string.
fn script_reads_session_id(script: &str) -> bool {
    let bytes = script.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut code = String::with_capacity(len);
    // Stack of open `${` brace depths inside template literals.
    let mut template_braces: Vec<usize> = Vec::new();
    enum Mode {
        Code,
        SingleQuote,
        DoubleQuote,
        Template,
        LineComment,
        BlockComment,
    }
    let mut mode = Mode::Code;
    while i < len {
        match mode {
            Mode::Code => {
                if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
                    mode = Mode::LineComment;
                    i += 2;
                } else if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    mode = Mode::BlockComment;
                    i += 2;
                } else if bytes[i] == b'\'' {
                    mode = Mode::SingleQuote;
                    code.push(' ');
                    i += 1;
                } else if bytes[i] == b'"' {
                    mode = Mode::DoubleQuote;
                    code.push(' ');
                    i += 1;
                } else if bytes[i] == b'`' {
                    mode = Mode::Template;
                    code.push(' ');
                    i += 1;
                } else if bytes[i] == b'{' && !template_braces.is_empty() {
                    *template_braces.last_mut().expect("non-empty") += 1;
                    code.push('{');
                    i += 1;
                } else if bytes[i] == b'}' && !template_braces.is_empty() {
                    let depth = template_braces.last_mut().expect("non-empty");
                    if *depth == 0 {
                        template_braces.pop();
                        mode = Mode::Template;
                        code.push(' ');
                    } else {
                        *depth -= 1;
                        code.push('}');
                    }
                    i += 1;
                } else {
                    let ch = script[i..].chars().next().expect("valid utf8");
                    code.push(ch);
                    i += ch.len_utf8();
                }
            }
            Mode::SingleQuote => {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    if bytes[i] == b'\'' {
                        mode = Mode::Code;
                    }
                    i += 1;
                }
            }
            Mode::DoubleQuote => {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else {
                    if bytes[i] == b'"' {
                        mode = Mode::Code;
                    }
                    i += 1;
                }
            }
            Mode::Template => {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 2;
                } else if bytes[i] == b'$' && i + 1 < len && bytes[i + 1] == b'{' {
                    template_braces.push(0);
                    mode = Mode::Code;
                    code.push(' ');
                    i += 2;
                } else {
                    if bytes[i] == b'`' {
                        mode = Mode::Code;
                    }
                    i += 1;
                }
            }
            Mode::LineComment => {
                if bytes[i] == b'\n' {
                    mode = Mode::Code;
                    code.push('\n');
                }
                i += 1;
            }
            Mode::BlockComment => {
                if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    mode = Mode::Code;
                    code.push(' ');
                    i += 2;
                } else {
                    i += 1;
                }
            }
        }
    }
    const NEEDLE: &str = ".session_id";
    code.match_indices(NEEDLE).any(|(at, _)| {
        !code[at + NEEDLE.len()..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
    })
}

/// Applies an RFC 7386 JSON Merge Patch (`patch`) onto `target` in place.
fn rfc7386_merge_patch(target: &mut Value, patch: &Value) {
    if let Value::Object(patch_map) = patch {
        if !target.is_object() {
            *target = Value::Object(serde_json::Map::new());
        }
        let target_map = target.as_object_mut().expect("object ensured above");
        for (key, value) in patch_map {
            if value.is_null() {
                target_map.remove(key);
            } else {
                let entry = target_map.entry(key.clone()).or_insert(Value::Null);
                rfc7386_merge_patch(entry, value);
            }
        }
    } else {
        *target = patch.clone();
    }
}

fn is_exec_script_header(text: &str) -> bool {
    text.starts_with("Script ")
        && text.contains("\nWall time ")
        && text.trim_end().ends_with("Output:")
}

fn output_text_blocks(output: &Value) -> Vec<String> {
    match output {
        Value::Array(items) => items
            .iter()
            .filter_map(|block| {
                block
                    .get("text")
                    .and_then(Value::as_str)
                    .or_else(|| block.as_str())
                    .map(str::to_string)
            })
            .collect(),
        Value::String(text) => match text.split_once("\nOutput:\n") {
            Some((_, rest)) => vec![rest.to_string()],
            None => vec![text.clone()],
        },
        _ => Vec::new(),
    }
}

struct ExecOutputEntries {
    /// `(result_index, session_id, latest_activity)` for results that yielded without an exit code.
    running: Vec<(usize, String, Option<String>)>,
    /// Indices of results that already completed (`exit_code` present or `undefined` session id).
    finished_indices: HashSet<usize>,
}

/// Parses an `exec` tool call output, keeping each command's 0-based position among all command
/// results so yielded commands keep their own command title even when earlier commands in the same
/// script finished first. When `allow_bare_id` is true (the script called `exec_command` and
/// referenced `session_id`), bare numeric outputs like `text(r.session_id)` are also recognized.
fn exec_output_entries(output: &Value, allow_bare_id: bool) -> ExecOutputEntries {
    let mut running = Vec::new();
    let mut finished_indices = HashSet::new();
    let mut result_index = 0usize;

    for raw in output_text_blocks(output) {
        let trimmed = raw.trim();
        if trimmed.is_empty() || is_exec_script_header(trimmed) {
            continue;
        }
        if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
            let is_command_result = map.contains_key("exit_code")
                || map.contains_key("session_id")
                || map.contains_key("chunk_id")
                || map.contains_key("wall_time_seconds");
            if !is_command_result {
                continue;
            }
            if map.get("exit_code").is_some_and(|value| !value.is_null()) {
                finished_indices.insert(result_index);
                result_index += 1;
            } else if let Some(id) = session_id_from_value(map.get("session_id")) {
                let latest = map
                    .get("output")
                    .and_then(Value::as_str)
                    .and_then(super::background::latest_activity_from_text);
                running.push((result_index, id, latest));
                result_index += 1;
            } else {
                finished_indices.insert(result_index);
                result_index += 1;
            }
            continue;
        }
        if !allow_bare_id {
            continue;
        }
        if is_bare_session_id(trimmed) {
            running.push((result_index, trimmed.to_string(), None));
            result_index += 1;
        } else if matches!(trimmed, "undefined" | "null") {
            finished_indices.insert(result_index);
            result_index += 1;
        } else if trimmed.contains('\n') {
            let lines: Vec<&str> = trimmed
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .collect();
            if !lines.is_empty()
                && lines
                    .iter()
                    .all(|line| is_bare_session_id(line) || matches!(*line, "undefined" | "null"))
            {
                for line in lines {
                    if is_bare_session_id(line) {
                        running.push((result_index, line.to_string(), None));
                    } else {
                        finished_indices.insert(result_index);
                    }
                    result_index += 1;
                }
            }
        }
    }

    ExecOutputEntries {
        running,
        finished_indices,
    }
}

fn command_execution_title(item: &Value) -> Option<String> {
    item.get("command")
        .and_then(Value::as_array)
        .and_then(|parts| parts.last())
        .and_then(Value::as_str)
        .or_else(|| {
            item.get("parsed_cmd")
                .and_then(Value::as_array)
                .and_then(|parts| parts.first())
                .and_then(|part| part.get("cmd"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|cmd| !cmd.is_empty())
        .map(|cmd| cut(cmd.lines().next().unwrap_or(cmd), MAX_TITLE_CHARS))
}

impl RolloutFacts {
    fn reconcile_world_state_command_sessions(&mut self) {
        let sessions = self
            .command_sessions_state
            .get("sessions")
            .and_then(Value::as_object);
        let omitted = self
            .command_sessions_state
            .get("omitted")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mut running_ids = Vec::new();
        let mut running_set = HashSet::new();
        let mut exited_set = HashSet::new();
        if let Some(sessions) = sessions {
            for (key, entry) in sessions {
                let Some(id) = session_id_from_value(entry.get("session_id")).or_else(|| {
                    let trimmed = key.trim();
                    is_bare_session_id(trimmed).then(|| trimmed.to_string())
                }) else {
                    continue;
                };
                match entry.get("status").and_then(Value::as_str) {
                    Some("Running") => {
                        if running_set.insert(id.clone()) {
                            running_ids.push(id);
                        }
                    }
                    Some("Exited") => {
                        exited_set.insert(id);
                    }
                    _ => {}
                }
            }
        }
        let mut still_running = Vec::with_capacity(self.running.len());
        for mut run in self.running.drain(..) {
            let ended =
                exited_set.contains(&run.id) || (omitted == 0 && !running_set.contains(&run.id));
            if ended {
                run.ended_at_ms = Some(self.last_at);
                self.finished.insert(0, run);
                self.finished.truncate(FINISHED_KEPT);
            } else {
                still_running.push(run);
            }
        }
        self.running = still_running;
        let unseen: Vec<String> = running_ids
            .into_iter()
            .filter(|id| !self.running.iter().any(|run| run.id == *id))
            .collect();
        let recent = std::mem::take(&mut self.recent_exec_commands);
        // Only guess a title when exactly one command and one unseen running session match,
        // so `agent_job_runs` never searches for the wrong command text.
        let single_title = (unseen.len() == 1 && recent.len() == 1)
            .then(|| recent.into_iter().next())
            .flatten();
        for id in unseen {
            let title = single_title.clone().unwrap_or_default();
            self.running.push(Run {
                id,
                title,
                started_at_ms: self.last_at,
                ended_at_ms: None,
                status: None,
                latest_activity: None,
            });
        }
    }

    fn observe(&mut self, line: &[u8]) {
        let text = String::from_utf8_lossy(line);
        let wanted = [
            "\"world_state\"",
            "\"custom_tool_call",
            "\"CommandExecution\"",
            "\"session_meta\"",
            "\"task_complete\"",
            "\"turn_aborted\"",
        ];
        if !wanted.iter().any(|marker| text.contains(marker)) {
            return;
        }
        let Ok(record) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if let Some(at) = timestamp(&record) {
            self.last_at = at;
        }
        let payload = &record["payload"];
        match (record["type"].as_str(), payload["type"].as_str()) {
            // A new or resumed Codex starts with no terminals: the old process's died with it.
            // Keep `command_sessions_state` because Codex carries its world-state baseline over
            // a resume and sends merge patches against it.
            (Some("session_meta"), _) => {
                self.pending.clear();
                self.early_completed.clear();
                self.recent_exec_commands.clear();
                self.running.clear();
            }
            (Some("event_msg"), Some("task_complete" | "turn_aborted")) => {
                self.early_completed.clear();
            }
            (Some("world_state"), _) => {
                if let Some(agents_md) = payload.pointer("/state/agents_md") {
                    let directory = agents_md["directory"].as_str().map(str::to_string);
                    let text = agents_md["text"].as_str().unwrap_or_default();
                    let (global, project) = agents_md_parts(directory.is_some(), text);
                    self.agents_md = Some((directory, global, project));
                }
                let is_full = payload.get("full").and_then(Value::as_bool) == Some(true);
                let cs_update = payload.pointer("/state/command_sessions");
                if is_full {
                    if let Some(cs) = cs_update {
                        self.saw_command_sessions = true;
                        self.command_sessions_state = cs.clone();
                        self.reconcile_world_state_command_sessions();
                    } else if self.saw_command_sessions {
                        self.command_sessions_state = Value::Null;
                        self.reconcile_world_state_command_sessions();
                    }
                } else if let Some(cs_patch) = cs_update {
                    self.saw_command_sessions = true;
                    rfc7386_merge_patch(&mut self.command_sessions_state, cs_patch);
                    self.reconcile_world_state_command_sessions();
                }
            }
            (Some("response_item"), Some("custom_tool_call")) if payload["name"] == "exec" => {
                let script = payload["input"].as_str().unwrap_or_default();
                let commands = exec_commands(script);
                if let (Some(call), false) = (payload["call_id"].as_str(), commands.is_empty()) {
                    self.pending.insert(
                        call.to_string(),
                        PendingExec {
                            commands,
                            started_at_ms: self.last_at,
                            prints_session_id: script_reads_session_id(script),
                        },
                    );
                }
            }
            (Some("response_item"), Some("custom_tool_call_output")) => {
                let pending = payload["call_id"]
                    .as_str()
                    .and_then(|call| self.pending.remove(call));
                let Some(pending) = pending else {
                    // Follow-up outputs (e.g. `write_stdin`) update an already-running terminal's
                    // latest activity line when they carry output for its session id.
                    for (_, id, latest) in exec_output_entries(&payload["output"], false).running {
                        if let (Some(latest), Some(run)) =
                            (latest, self.running.iter_mut().find(|run| run.id == id))
                        {
                            run.latest_activity = Some(latest);
                        }
                    }
                    return;
                };
                let parsed = exec_output_entries(&payload["output"], pending.prints_session_id);
                let mut handled_indices = parsed.finished_indices;
                for (index, id, latest_activity) in parsed.running {
                    handled_indices.insert(index);
                    let title = pending
                        .commands
                        .get(index)
                        .or(pending.commands.last())
                        .map(|command| {
                            cut(command.lines().next().unwrap_or(command), MAX_TITLE_CHARS)
                        })
                        .unwrap_or_default();
                    self.running.retain(|run| run.id != id);
                    if let Some(done) = self.early_completed.remove(&id) {
                        let title = if title.is_empty() {
                            done.title.unwrap_or_default()
                        } else {
                            title
                        };
                        self.finished.insert(
                            0,
                            Run {
                                id,
                                title,
                                started_at_ms: pending.started_at_ms,
                                ended_at_ms: Some(done.ended_at_ms),
                                status: Some(done.status),
                                latest_activity,
                            },
                        );
                        self.finished.truncate(FINISHED_KEPT);
                    } else {
                        self.running.push(Run {
                            id,
                            title,
                            started_at_ms: pending.started_at_ms,
                            ended_at_ms: None,
                            status: None,
                            latest_activity,
                        });
                    }
                }
                self.recent_exec_commands = pending
                    .commands
                    .into_iter()
                    .enumerate()
                    .filter(|(idx, _)| !handled_indices.contains(idx))
                    .map(|(_, cmd)| cut(cmd.lines().next().unwrap_or(&cmd), MAX_TITLE_CHARS))
                    .collect();
                if self.pending.is_empty() {
                    self.early_completed.clear();
                }
            }
            (Some("event_msg"), Some("item_completed"))
                if payload.pointer("/item/type").and_then(Value::as_str)
                    == Some("CommandExecution") =>
            {
                let item = &payload["item"];
                let Some(id) = session_id_from_value(item.get("process_id")) else {
                    return;
                };
                let ended_at_ms = payload["completed_at_ms"].as_i64().unwrap_or(self.last_at);
                let status = match (item["status"].as_str(), item["exit_code"].as_i64()) {
                    (Some("completed"), Some(0) | None) => "completed",
                    (Some("completed"), Some(_)) | (Some("failed"), _) => "failed",
                    _ => "stopped",
                }
                .to_string();
                if let Some(at) = self.running.iter().position(|run| run.id == id) {
                    let mut run = self.running.remove(at);
                    run.ended_at_ms = Some(ended_at_ms);
                    run.status = Some(status);
                    if run.title.is_empty() {
                        if let Some(cmd) = command_execution_title(item) {
                            run.title = cmd;
                        }
                    }
                    self.finished.insert(0, run);
                    self.finished.truncate(FINISHED_KEPT);
                } else if !self.pending.is_empty() {
                    if self.early_completed.len() >= EARLY_COMPLETED_CAP
                        && !self.early_completed.contains_key(&id)
                    {
                        if let Some(oldest) = self
                            .early_completed
                            .iter()
                            .min_by_key(|(_, entry)| entry.ended_at_ms)
                            .map(|(key, _)| key.clone())
                        {
                            self.early_completed.remove(&oldest);
                        }
                    }
                    self.early_completed.insert(
                        id,
                        EarlyCompleted {
                            ended_at_ms,
                            status,
                            title: command_execution_title(item),
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
struct CacheEntry {
    version: TranscriptFileVersion,
    consumed_to: u64,
    seam: TranscriptSeam,
    facts: Arc<RolloutFacts>,
}

type RolloutSlot = Arc<Mutex<Option<CacheEntry>>>;

fn rollout_slot(path: &Path) -> RolloutSlot {
    static SLOTS: OnceLock<Mutex<PathSlots<Option<CacheEntry>>>> = OnceLock::new();
    SLOTS
        .get_or_init(|| Mutex::new(PathSlots::new(CACHED_ROLLOUTS)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .slot(path)
}

/// The facts of the rollout at `path`, reading only what was appended since the last call.
pub(super) fn scan_rollout(path: &Path) -> std::io::Result<Arc<RolloutFacts>> {
    let slot = rollout_slot(path);
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let version = read_transcript_file_version(path)?;
    if let Some(entry) = guard.as_ref() {
        if entry.version == version {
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
            facts: Arc::new(RolloutFacts::default()),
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
                BoundedLine::Eof => break,
                BoundedLine::Line { bytes_read } => {
                    facts.observe(&line);
                    entry.consumed_to += bytes_read;
                }
                BoundedLine::Oversized { bytes_read } => {
                    entry.consumed_to += bytes_read;
                }
            }
        }
        entry.seam = TranscriptSeam::capture(&file, entry.consumed_to)?;
    }
    entry.version = version;
    let facts = Arc::clone(&entry.facts);
    *guard = Some(entry);
    Ok(facts)
}

fn agents_md_parts(has_directory: bool, text: &str) -> (bool, bool) {
    match text.split_once(PROJECT_DOC_SEPARATOR) {
        Some((global, project)) => (!global.trim().is_empty(), !project.trim().is_empty()),
        None if has_directory => (false, !text.trim().is_empty()),
        None => (!text.trim().is_empty(), false),
    }
}

/// The AGENTS.md files behind Codex's loaded text: the global one (`$CODEX_HOME`) when the text
/// has its part, then each project folder's from the repository root down to `directory`.
fn memory_files(
    directory: Option<&str>,
    global: bool,
    project: bool,
    codex_home: &Path,
) -> Vec<Value> {
    let pick = |folder: &Path| {
        ["AGENTS.override.md", "AGENTS.md"]
            .iter()
            .map(|name| folder.join(name))
            .find(|path| path.is_file())
    };
    let mut files = Vec::new();
    if global {
        if let Some(path) = pick(codex_home) {
            files.push(
                json!({"path": path.to_string_lossy(), "kind": "User", "tokens": Value::Null}),
            );
        }
    }
    if let (true, Some(directory)) = (project, directory) {
        let directory = Path::new(directory);
        let mut folders = Vec::new();
        for folder in directory.ancestors() {
            folders.push(folder);
            if folder.join(".git").exists() {
                break;
            }
        }
        if !folders
            .last()
            .is_some_and(|root| root.join(".git").exists())
        {
            folders.truncate(1);
        }
        for folder in folders.into_iter().rev() {
            if let Some(path) = pick(folder) {
                files.push(
                    json!({"path": path.to_string_lossy(), "kind": "Project", "tokens": Value::Null}),
                );
            }
        }
    }
    files
}

fn run_value(run: &Run) -> Value {
    let at = |ms: i64| {
        chrono::DateTime::from_timestamp_millis(ms)
            .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    };
    json!({
        "id": run.id,
        "kind": "shell",
        "title": run.title,
        "command": run.title,
        "status": run.status,
        "startedAt": at(run.started_at_ms),
        "endedAt": run.ended_at_ms.and_then(at),
        "latestActivity": run.latest_activity,
    })
}

/// Checked variant of [`read_codex_running_background_tasks`]: returns `None` when
/// `agentSessionPath` is set but the rollout could not be read, so callers avoid clearing a
/// persisted background-work marker on a transient read error.
pub(crate) fn try_read_codex_running_background_tasks(
    session: &Value,
) -> Option<Vec<crate::session_chat_terminal_activity::SessionChatBackgroundTask>> {
    let Some(path) = session
        .pointer("/runtimeSettings/agentSessionPath")
        .and_then(Value::as_str)
    else {
        return Some(Vec::new());
    };
    let facts = scan_rollout(Path::new(path)).ok()?;
    Some(
        facts
            .running
            .iter()
            .map(
                |run| crate::session_chat_terminal_activity::SessionChatBackgroundTask {
                    id: run.id.clone(),
                    kind: "shell",
                    title: run.title.clone(),
                    command: Some(run.title.clone()),
                    started_at: chrono::DateTime::from_timestamp_millis(run.started_at_ms)
                        .unwrap_or_default()
                        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                    latest_activity: run.latest_activity.clone(),
                    output_file: None,
                },
            )
            .collect(),
    )
}

/// Running Codex background terminals read from the session's rollout transcript, for the chat's
/// Background pill when the session is idle.
pub(crate) fn read_codex_running_background_tasks(
    session: &Value,
) -> Vec<crate::session_chat_terminal_activity::SessionChatBackgroundTask> {
    try_read_codex_running_background_tasks(session).unwrap_or_default()
}

/// The program that runs Codex for this session: the live process's while it is still on disk
/// (with its script for a `node codex.js` install), else the `codex` on this computer.
fn codex_program(
    live: Option<&(Vec<String>, Vec<(String, String)>)>,
    home: &Path,
) -> Option<Vec<String>> {
    super::agents::agent_program(
        live.map(|(arguments, _)| arguments.as_slice()),
        "codex",
        home,
    )
}

fn mcp_cache() -> &'static AsyncSectionCache<String, Vec<Value>> {
    static CACHE: OnceLock<AsyncSectionCache<String, Vec<Value>>> = OnceLock::new();
    CACHE.get_or_init(|| AsyncSectionCache::new(32))
}

fn mcp_cache_key(session_id: &str, folder: Option<&Path>, active: bool) -> String {
    format!(
        "{}\u{0}{}",
        if active { session_id } else { "" },
        folder
            .map(|folder| folder.to_string_lossy())
            .unwrap_or_default()
    )
}

fn compute_codex_mcp_servers(session: &Value, home: &Path, folder: Option<&Path>) -> Vec<Value> {
    let live = super::agents::live_launch(session, home);
    let environment = live
        .as_ref()
        .map(|(_, environment)| environment.clone())
        .unwrap_or_default();
    codex_program(live.as_ref(), home)
        .and_then(|program| list_mcp_servers(&program, &environment, folder))
        .unwrap_or_default()
}

fn list_mcp_servers(
    program: &[String],
    environment: &[(String, String)],
    folder: Option<&Path>,
) -> Option<Vec<Value>> {
    let mut command = Command::new(program.first()?);
    command.args(&program[1..]).args(["mcp", "list", "--json"]);
    if !environment.is_empty() {
        command.env_clear();
        command.envs(environment.iter().map(|(name, value)| (name, value)));
    }
    if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
        command.current_dir(folder);
    }
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::platform::process::NoConsoleWindow::no_console_window(&mut command);
    let mut child = command.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        let _ = stdout.read_to_string(&mut text);
        text
    });
    let deadline = Instant::now() + MCP_LIST_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let text = reader.join().ok()?;
    let listed: Value = serde_json::from_str(text.trim()).ok()?;
    Some(
        listed
            .as_array()?
            .iter()
            .filter(|server| server["enabled"] == true)
            .filter_map(|server| {
                let name = server["name"].as_str()?;
                (name != CONNECTORS_SERVER).then(|| {
                    json!({
                        "key": name,
                        "name": name,
                        "tools": Value::Null,
                        "status": if server["auth_status"] == "not_logged_in" { "needsAuth" } else { "connected" },
                        "scope": Value::Null,
                    })
                })
            })
            .collect(),
    )
}

fn fill_rollout_sections(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    codex_home: &Path,
    result: &mut Value,
) {
    let transcript = crate::session_chat_read::resolve_session_chat_read_state(
        state, project_id, session_id, None,
    )
    .ok()
    .and_then(|resolution| resolution.transcript().1.map(Path::to_path_buf));
    let Some(facts) = transcript
        .as_deref()
        .and_then(|path| scan_rollout(path).ok())
    else {
        return;
    };
    if let Some((directory, global, project)) = facts.agents_md.as_ref() {
        let files = memory_files(directory.as_deref(), *global, *project, codex_home);
        if !files.is_empty() {
            result["memoryFiles"] = Value::Array(files);
        }
    }
    if !facts.running.is_empty() || !facts.finished.is_empty() {
        result["background"] = json!({
            "running": facts.running.iter().map(run_value).collect::<Vec<_>>(),
            "finished": facts.finished.iter().map(run_value).collect::<Vec<_>>(),
        });
    }
}

/// Non-blocking progressive Codex read: never blocks on `codex mcp list` or workspace connectors.
pub(super) fn read_codex_details_progressive(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    session: &Value,
    folder: Option<&Path>,
    result: &mut Value,
    pending: &mut Vec<&'static str>,
) {
    let home = state.paths.home_dir.clone();
    let active = !super::agents::session_is_inactive(session);
    let key = mcp_cache_key(session_id, folder, active);
    let session_owned = session.clone();
    let home_owned = home.clone();
    let folder_owned = folder.map(Path::to_path_buf);

    let workspace = super::connectors::workspace_group_progressive(state, project_id, session_id);
    let servers = mcp_cache().get_or_start(key, MCP_LIST_FRESH_FOR, false, move || {
        compute_codex_mcp_servers(&session_owned, &home_owned, folder_owned.as_deref())
    });

    let connectors_pending = workspace.is_pending() || servers.is_pending();
    let workspace_val = workspace.into_ready().flatten();
    let servers_val = servers.into_ready().unwrap_or_default();
    if workspace_val.is_some() || !servers_val.is_empty() {
        result["connectors"] = json!({"workspace": workspace_val, "servers": servers_val});
    }
    if connectors_pending && !pending.contains(&"connectors") {
        pending.push("connectors");
    }

    let codex_home = ghostex_paths::agent_homes::codex_default_home(&home);
    fill_rollout_sections(state, project_id, session_id, &codex_home, result);
}

/// Fills Connectors, Memory files and Background tasks for a Codex session (legacy / CLI callers).
/// Runs workspace connectors, `codex mcp list` (time-boxed + cached), and rollout scan in parallel.
pub(super) fn read_codex_details(
    state: &AppState,
    project_id: &str,
    session_id: &str,
    session: &Value,
    folder: Option<&Path>,
    result: &mut Value,
) {
    let home = state.paths.home_dir.clone();
    let active = !super::agents::session_is_inactive(session);
    let key = mcp_cache_key(session_id, folder, active);

    let (workspace, servers, rollout_extra) = std::thread::scope(|scope| {
        let ws_handle =
            scope.spawn(|| super::connectors::workspace_group(state, project_id, session_id));
        let mcp_handle = scope.spawn(|| {
            let session_owned = session.clone();
            let home_owned = home.clone();
            let folder_owned = folder.map(Path::to_path_buf);
            mcp_cache()
                .get_or_wait(
                    key,
                    MCP_LIST_FRESH_FOR,
                    false,
                    MCP_LIST_SYNC_WAIT,
                    move || {
                        compute_codex_mcp_servers(
                            &session_owned,
                            &home_owned,
                            folder_owned.as_deref(),
                        )
                    },
                )
                .unwrap_or_default()
        });
        let rollout_handle = scope.spawn(|| {
            let codex_home = ghostex_paths::agent_homes::codex_default_home(&home);
            let mut extra = json!({});
            fill_rollout_sections(state, project_id, session_id, &codex_home, &mut extra);
            extra
        });
        (
            ws_handle.join().ok().flatten(),
            mcp_handle.join().ok().unwrap_or_default(),
            rollout_handle.join().ok(),
        )
    });

    if workspace.is_some() || !servers.is_empty() {
        result["connectors"] = json!({"workspace": workspace, "servers": servers});
    }
    if let Some(Value::Object(extra_map)) = rollout_extra {
        if let Some(target) = result.as_object_mut() {
            for (k, v) in extra_map {
                target.insert(k, v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn bump_mtime(path: &Path, secs: u64) {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
            .unwrap();
    }

    fn exec_launch_lines(call_id: &str, session_id: i64, cmd: &str) -> String {
        let call = json!({
            "type": "response_item",
            "timestamp": "2026-12-28T10:00:01.000Z",
            "payload": {
                "type": "custom_tool_call",
                "name": "exec",
                "call_id": call_id,
                "input": format!("tools.exec_command(\"{cmd}\")"),
            }
        });
        let output = json!({
            "type": "response_item",
            "timestamp": "2026-12-28T10:00:02.000Z",
            "payload": {
                "type": "custom_tool_call_output",
                "call_id": call_id,
                "output": [{"text": format!("{{\"session_id\":{session_id}}}")}],
            }
        });
        format!("{call}\n{output}\n")
    }

    #[test]
    fn rollout_cache_keeps_over_16_sessions_and_handles_append_rewrite_swap_and_rewind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut paths = Vec::new();
        let mut first = Vec::new();
        for idx in 0..32usize {
            let path = dir.path().join(format!("rollout-{idx:02}.jsonl"));
            std::fs::write(
                &path,
                exec_launch_lines(&format!("c-{idx}"), 100 + idx as i64, "sleep 60"),
            )
            .unwrap();
            let facts = scan_rollout(&path).unwrap();
            assert!(facts.has_running_background());
            first.push(facts);
            paths.push(path);
        }
        // All 32 (> old CACHED_ROLLOUTS=16) hit Arc cache on second pass.
        for (idx, path) in paths.iter().enumerate() {
            let again = scan_rollout(path).unwrap();
            assert!(Arc::ptr_eq(&first[idx], &again));
        }

        let target = &paths[0];
        bump_mtime(target, 1_798_401_000);
        let before_done = scan_rollout(target).unwrap();
        assert!(before_done.has_running_background());

        // Partial line write followed by completion ends the running command.
        let completed = format!(
            "{}\n",
            json!({
                "type": "event_msg",
                "timestamp": "2026-12-28T10:00:10.000Z",
                "payload": {
                    "type": "item_completed",
                    "completed_at_ms": 1_798_401_010_000i64,
                    "item": {"type": "CommandExecution", "process_id": "100", "status": "completed", "exit_code": 0}
                }
            })
        );
        let split = completed.len() / 2;
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(target)
                .unwrap();
            f.write_all(&completed.as_bytes()[..split]).unwrap();
        }
        bump_mtime(target, 1_798_401_010);
        assert!(scan_rollout(target).unwrap().has_running_background());
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(target)
                .unwrap();
            f.write_all(&completed.as_bytes()[split..]).unwrap();
        }
        bump_mtime(target, 1_798_401_020);
        assert!(!scan_rollout(target).unwrap().has_running_background());

        // Atomic swap (inode replacement) resets cleanly to a fresh running command.
        let tmp = dir.path().join("swap-rollout.tmp");
        std::fs::write(&tmp, exec_launch_lines("c-swap", 999, "watch test")).unwrap();
        bump_mtime(&tmp, 1_798_401_020);
        std::fs::rename(&tmp, target).unwrap();
        let swapped = scan_rollout(target).unwrap();
        assert!(swapped.has_running_background());
        assert_eq!(swapped.running[0].id, "999");

        // Shrink/rewind to empty clears state.
        std::fs::write(target, b"").unwrap();
        bump_mtime(target, 1_798_401_030);
        assert!(!scan_rollout(target).unwrap().has_running_background());
    }
}

#[cfg(test)]
#[path = "codex_tests.rs"]
mod codex_tests;
