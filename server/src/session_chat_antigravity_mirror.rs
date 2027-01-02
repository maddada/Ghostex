/*
CDXC:AgentProviders 2026-09-03:
Antigravity CLI (`agy`) keeps its conversation store encrypted
(`~/.gemini/antigravity-cli/conversations/<id>.pb|.db`, 8.0 bits/byte), but it
also appends a plaintext step log per conversation that its own checkpoint
summaries point the model at:

    ~/.gemini/antigravity-cli/brain/<conversationId>/.system_generated/logs/
        transcript_full.jsonl   # 1.1.24+: real tool-arg values
        transcript.jsonl        # every build: arg values JSON-stringified

Its hooks name that file (`transcriptPath`) and the conversation
(`conversationId`) on every event, which the hook receiver already stores as
`agentSessionPath` / `agentSessionId`. Each line is ONE trajectory step:

    {"step_index": 7, "source": "MODEL", "type": "PLANNER_RESPONSE",
     "status": "DONE", "created_at": "2026-09-02T19:36:02Z",
     "content": "pong", "thinking": "**…**", "tool_calls": [{"name": …, "args": {…}}]}

    USER_EXPLICIT / USER_INPUT       the prompt, wrapped in <USER_REQUEST> plus
                                     harness metadata tags
    MODEL / PLANNER_RESPONSE         any of thinking, content, tool_calls in ONE step
    MODEL / <tool type> or GENERIC   the tool's result text (RUN_COMMAND,
                                     VIEW_FILE, … before 1.1.24; GENERIC after)
    SYSTEM / CHECKPOINT              a compaction's summary, shown as a
                                     "Context compacted" row
    SYSTEM / CONVERSATION_HISTORY    harness bookkeeping, never shown

A planner step carries the model's thinking AND its answer or tool calls in one
record, while the chat contract decodes one message per line, so the thinking
would vanish. This module mirrors the raw log into a Ghostex-owned jsonl in
the gxserver state dir where every step becomes one or two rows, tool results
lose their `Created At:` headers, and the older build's stringified args are
parsed back.

The thinking becomes a reasoning row of its own (the 2026-10-25 DECISION on
`mirror_rows_for_step`). The mirror is what the chat pipeline tails; the same
freshen-before-read and rename-on-rewrite contract as the Cursor and Hermes
mirrors applies, so `session_chat_decode_antigravity.rs` stays line-local.
*/

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::hash::Hasher;
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use serde_json::{json, Map, Value};

use crate::read_on::ReadOn;
use crate::resume_lookup::home_dir;
use crate::session_chat::{extract_string, parse_json_object};
use crate::session_chat_antigravity_turn_error::{database_stamp, step_errors, Stamp, StepError};

const ANTIGRAVITY_SESSION_ID_MAX_LENGTH: usize = 128;
pub(crate) const ANTIGRAVITY_TRANSCRIPT_FILE_NAMES: [&str; 2] =
    ["transcript_full.jsonl", "transcript.jsonl"];

pub(crate) fn is_safe_antigravity_session_id(session_id: &str) -> bool {
    !session_id.is_empty()
        && session_id.len() <= ANTIGRAVITY_SESSION_ID_MAX_LENGTH
        && session_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// `~/.gemini/antigravity-cli`, the CLI's app data directory (its own log
/// calls it `appDataDir`; the skills resolver already assumes the same root).
pub(crate) fn antigravity_app_data_dir() -> PathBuf {
    home_dir().join(".gemini").join("antigravity-cli")
}

/// The app data directory a conversation lives in: the private profile's for one made there
/// (acp/antigravity_profile.rs), the user's own for every other.
pub(crate) fn antigravity_app_data_dir_for(session_id: &str) -> PathBuf {
    let home = home_dir();
    if crate::acp::antigravity_profile::serves_conversation(&home, session_id) {
        crate::acp::antigravity_profile::app_data_dir(&home)
    } else {
        antigravity_app_data_dir()
    }
}

fn antigravity_mirror_dir() -> PathBuf {
    ghostex_paths::GhostexPaths::resolve()
        .gxserver_state_dir()
        .join("antigravity-chat-mirror")
}

/// The raw step log for a conversation, preferring the `_full` variant whose
/// tool args are real JSON values.
pub(crate) fn find_antigravity_transcript(session_id: &str) -> Option<PathBuf> {
    if !is_safe_antigravity_session_id(session_id) {
        return None;
    }
    let logs_dir = antigravity_app_data_dir_for(session_id)
        .join("brain")
        .join(session_id)
        .join(".system_generated")
        .join("logs");
    ANTIGRAVITY_TRANSCRIPT_FILE_NAMES
        .iter()
        .map(|name| logs_dir.join(name))
        .find(|candidate| candidate.is_file())
}

/// The conversation id a hook-supplied raw path belongs to:
/// `…/brain/<id>/.system_generated/logs/<file>`.
fn session_id_from_raw_path(path: &Path) -> Option<String> {
    let mut ancestors = path.ancestors();
    ancestors.next()?; // the file itself
    let logs = ancestors.next()?;
    let system_generated = ancestors.next()?;
    if logs.file_name().and_then(|name| name.to_str()) != Some("logs")
        || system_generated.file_name().and_then(|name| name.to_str()) != Some(".system_generated")
    {
        return None;
    }
    let id = ancestors
        .next()?
        .file_name()
        .and_then(|name| name.to_str())?
        .to_string();
    is_safe_antigravity_session_id(&id).then_some(id)
}

/* ------------------------------------------------------------ step rows */

const USER_REQUEST_OPEN: &str = "<USER_REQUEST>";
const USER_REQUEST_CLOSE: &str = "</USER_REQUEST>";

/// The prompt the user typed, without the harness's metadata envelope. A
/// record with no envelope is taken whole.
pub(crate) fn antigravity_user_text(content: &str) -> String {
    let Some(start) = content.find(USER_REQUEST_OPEN) else {
        return content.trim().to_string();
    };
    let body = &content[start + USER_REQUEST_OPEN.len()..];
    let body = match body.find(USER_REQUEST_CLOSE) {
        Some(end) => &body[..end],
        None => body,
    };
    body.trim().to_string()
}

/// Tool results open with two timestamp lines the TUI never shows.
fn antigravity_tool_output(content: &str) -> String {
    let mut lines = content.lines().peekable();
    while lines
        .peek()
        .is_some_and(|line| line.starts_with("Created At:") || line.starts_with("Completed At:"))
    {
        lines.next();
    }
    let rest: Vec<&str> = lines.collect();
    // Write and edit results end their first line with an instruction to the model that the
    // TUI never shows.
    let joined = rest
        .join("\n")
        .replace(
            " If relevant, proactively run terminal commands to execute this code for the USER. Don't ask for permission.",
            "",
        )
        .replace(
            "\nIf relevant, proactively run terminal commands to execute this code for the USER. Don't ask for permission.",
            "",
        );
    // The result body is indented with a run of tabs on some tools; fold
    // that indentation away without touching the text itself.
    joined
        .lines()
        .map(|line| line.strip_prefix("\t\t\t\t").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// `The command exited with code N.` with a non-zero N is the only structured
/// failure signal the result text carries.
///
/// Only a line that starts with the sentence counts: a file read that happens to contain it
/// (an older agy transcript, a build log) is not a failed call.
fn antigravity_tool_output_is_error(output: &str) -> bool {
    output.lines().any(|line| {
        ["The command exited with code ", "Command exited with code "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))
            .is_some_and(|rest| {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                digits.parse::<u32>().is_ok_and(|code| code != 0)
            })
    })
}

/// `transcript.jsonl` (and every pre-1.1.24 log) stores each arg value as its
/// JSON text (`"\"echo pong\""`, `"2000"`); give the UI the value back.
fn normalize_tool_args(args: &Value) -> Value {
    let Value::Object(record) = args else {
        return args.clone();
    };
    let mut normalized = Map::with_capacity(record.len());
    for (key, value) in record {
        let restored = match value {
            Value::String(text) => serde_json::from_str::<Value>(text)
                .ok()
                .filter(|parsed| !matches!(parsed, Value::Object(_) | Value::Array(_)))
                .unwrap_or_else(|| value.clone()),
            other => other.clone(),
        };
        normalized.insert(key.clone(), restored);
    }
    Value::Object(normalized)
}

fn antigravity_tool_calls(record: &Map<String, Value>) -> Vec<Value> {
    let Some(Value::Array(tool_calls)) = record.get("tool_calls") else {
        return Vec::new();
    };
    tool_calls
        .iter()
        .filter_map(|tool_call| {
            let tool_call = tool_call.as_object()?;
            let name = extract_string(tool_call.get("name")).unwrap_or_else(|| "tool".to_string());
            let args = tool_call
                .get("args")
                .map(normalize_tool_args)
                .unwrap_or(Value::Null);
            Some(json!({ "name": name, "args": args }))
        })
        .collect()
}

/* ------------------------------------------------------------ harness envelopes */

/// CDXC:SessionChat 2026-10-25 WHY:
/// agy hands the model harness notes wrapped in `<SYSTEM_MESSAGE>` (a background task's result, a restart notice) or `<EPHEMERAL_MESSAGE>` (reminders), each led by a sentence saying the user did not send it. Alone, such a note is a `SYSTEM` step the mirror never shows, but agy can merge it into another step's text (its `disable-system-message-merging` flag turns that off), and a user then read the raw tags and a task's output in the chat as if the agent had written them. Every text the mirror writes loses these envelopes, and the background-task ends they carry become rows of their own (`BackgroundTasks`). Only the two tags agy is known to write are matched.
const HARNESS_ENVELOPES: [(&str, &str); 2] = [
    (
        "SYSTEM_MESSAGE",
        "The following is a <SYSTEM_MESSAGE> not actually sent by the user. It is provided by the system as important information to pay attention to.",
    ),
    (
        "EPHEMERAL_MESSAGE",
        "The following is an <EPHEMERAL_MESSAGE> not actually sent by the user. It is provided by the system as a set of reminders and general important information to pay attention to. Do NOT respond to this message, just act accordingly.",
    ),
];

/// `text` without agy's harness envelopes, and the `<SYSTEM_MESSAGE>` bodies it carried. An
/// envelope the step cut off runs to the end of the text.
fn split_harness_envelopes(text: &str) -> (String, Vec<String>) {
    if !text.contains("_MESSAGE>") {
        return (text.to_string(), Vec::new());
    }
    let mut rest = text.to_string();
    let mut system_messages = Vec::new();
    for (tag, preamble) in HARNESS_ENVELOPES {
        rest = rest.replace(preamble, "");
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        while let Some(start) = rest.find(&open) {
            let body_start = start + open.len();
            let (body_end, end) = match rest[body_start..].find(&close) {
                Some(at) => (body_start + at, body_start + at + close.len()),
                None => (rest.len(), rest.len()),
            };
            if tag == "SYSTEM_MESSAGE" {
                system_messages.push(rest[body_start..body_end].to_string());
            }
            rest.replace_range(start..end, "");
        }
    }
    (rest.trim().to_string(), system_messages)
}

/// Strips leaked `<USER_REQUEST>...</USER_REQUEST>` harness echoes (often preceded by a lone
/// `user` role token, e.g. `ok user <USER_REQUEST>...`) that Gemini / Antigravity occasionally
/// emits inside `MODEL` `PLANNER_RESPONSE` replies (Q1129).
fn strip_leaked_user_request_tail(text: &str) -> String {
    if !text.contains(USER_REQUEST_OPEN) {
        return text.to_string();
    }
    let mut rest = text.to_string();
    while let Some(open_idx) = rest.find(USER_REQUEST_OPEN) {
        let prefix = &rest[..open_idx];
        let trimmed_prefix = prefix.trim_end();
        let cut_start = if let Some(before_user) = trimmed_prefix
            .strip_suffix("user")
            .or_else(|| trimmed_prefix.strip_suffix("USER"))
        {
            if before_user.is_empty()
                || before_user
                    .chars()
                    .last()
                    .is_some_and(|ch| ch.is_whitespace())
            {
                before_user.trim_end().len()
            } else {
                open_idx
            }
        } else {
            open_idx
        };
        let body_start = open_idx + USER_REQUEST_OPEN.len();
        let cut_end = match rest[body_start..].find(USER_REQUEST_CLOSE) {
            Some(rel) => body_start + rel + USER_REQUEST_CLOSE.len(),
            None => rest.len(),
        };
        rest.replace_range(cut_start..cut_end, "");
    }
    rest.trim().to_string()
}

/// A text field of a step without agy's harness envelopes. What an envelope leaves behind with no
/// word in it is dropped: Gemini sometimes echoes the system message it was given as its reply,
/// and once the echo is gone a stray `}` was all that remained.
fn step_text(record: &Map<String, Value>, key: &str) -> Option<String> {
    let text = extract_string(record.get(key))?;
    let (rest, bodies) = split_harness_envelopes(&text);
    let emptied = (!bodies.is_empty() || rest != text) && !rest.chars().any(char::is_alphanumeric);
    (!emptied && !rest.is_empty()).then_some(rest)
}

/* ------------------------------------------------------------ background tasks */

const BACKGROUND_TASK_LAUNCH: &str = "Tool is running as a background task with task id: ";
const BACKGROUND_TASK_DESCRIPTION: &str = "Task Description: ";
const BACKGROUND_TASK_END: &str = "Task id \"";
const BACKGROUND_TASK_RESULT: &str = "finished with result:";
const BACKGROUND_TASKS_STOPPED: &str = "background tasks have been stopped";
const BACKGROUND_TASK_SENDER: &str = "sender=";

/* ------------------------------------------------------------ subagents */

/// CDXC:SessionChat 2026-11-28 WHY:
/// agy's `invoke_subagent` result names the child it started in a JSON block after this sentence (`"conversationId": "<id>"`, agy 1.5.18). The chat's sub-agent chip reads a child id only from labels such as Claude's `agentId: <id>`, so the spawn row's result gets that line and its chip opens the child (session_chat_antigravity_fleet.rs).
const SUBAGENT_CREATED: &str = "Created the following subagent:";
const SUBAGENT_CONVERSATION_ID: &str = "\"conversationId\":";
/// How agy hands a conversation a message from another one: `[Message] timestamp=… sender=<id>
/// priority=… content=<text>`.
const MESSAGE_HEADER: &str = "[Message]";
const MESSAGE_CONTENT: &str = " content=";

/// The conversation an `invoke_subagent` result says it started.
fn spawned_subagent_id(output: &str) -> Option<String> {
    let after = &output[output.find(SUBAGENT_CREATED)? + SUBAGENT_CREATED.len()..];
    let rest = after[after.find(SUBAGENT_CONVERSATION_ID)? + SUBAGENT_CONVERSATION_ID.len()..]
        .trim_start()
        .strip_prefix('"')?;
    let id = &rest[..rest.find('"')?];
    is_safe_antigravity_session_id(id).then(|| id.to_string())
}

/// `(sender, text)` of a message another conversation sent this one, carried by a `SYSTEM` step.
fn conversation_message(record: &Map<String, Value>) -> Option<(String, String)> {
    if record.get("source").and_then(Value::as_str) != Some("SYSTEM") {
        return None;
    }
    let content = extract_string(record.get("content"))?;
    let (_, bodies) = split_harness_envelopes(&content);
    bodies.into_iter().find_map(|body| {
        let body = body.trim().strip_prefix(MESSAGE_HEADER)?;
        let at = body.find(MESSAGE_CONTENT)?;
        let sender = body[..at]
            .split_whitespace()
            .find_map(|word| word.strip_prefix(BACKGROUND_TASK_SENDER))?
            .to_string();
        let text = body[at + MESSAGE_CONTENT.len()..].trim().to_string();
        (!text.is_empty()).then_some((sender, text))
    })
}

/// One background task's end, as agy's system message reports it:
/// `… content=Task id "<id>" finished with result: <output>`.
struct TaskEnd {
    id: String,
    result: String,
}

fn task_ends(system_message: &str) -> Vec<TaskEnd> {
    let starts: Vec<usize> = system_message
        .match_indices(BACKGROUND_TASK_END)
        .map(|(start, _)| start)
        .collect();
    starts
        .iter()
        .enumerate()
        .filter_map(|(index, start)| {
            let rest = &system_message[start + BACKGROUND_TASK_END.len()..];
            let id_end = rest.find('"')?;
            let until = starts
                .get(index + 1)
                .map_or(system_message.len(), |next| *next);
            let section = &system_message[*start..until];
            let result = section
                .find(BACKGROUND_TASK_RESULT)
                .map(|at| {
                    section[at + BACKGROUND_TASK_RESULT.len()..]
                        .trim()
                        .to_string()
                })
                .unwrap_or_default();
            Some(TaskEnd {
                id: rest[..id_end].to_string(),
                result,
            })
        })
        .collect()
}

/// The exit code a command's result names (`The command exited with code 1.`, `Command exited with code 0.`).
fn result_exit_code(result: &str) -> Option<i64> {
    result.lines().find_map(|line| {
        let rest = ["The command exited with code ", "Command exited with code "]
            .iter()
            .find_map(|prefix| line.strip_prefix(prefix))?;
        let digits: String = rest
            .chars()
            .enumerate()
            .take_while(|(at, ch)| ch.is_ascii_digit() || (*at == 0 && *ch == '-'))
            .map(|(_, ch)| ch)
            .collect();
        digits.parse().ok()
    })
}

/// A background task's end in the `<task-notification>` shape Claude Code writes, which the chat
/// draws as the call it reports on (gx-chat-core `transcript/background_rows.rs`).
/// SEE-ALSO: packages/gx-chat-core/src/transcript/noise.rs (`parse_task_notifications` reads `status` and `summary`).
fn task_notification_text(id: &str, description: Option<&str>, result: &str) -> String {
    let exit_code = result_exit_code(result);
    let failed = exit_code.is_some_and(|code| code != 0);
    let command = match description {
        Some(description) => format!("Background command \"{description}\""),
        None => "Background command".to_string(),
    };
    let summary = match exit_code {
        Some(code) if failed => format!("{command} failed with exit code {code}"),
        Some(code) => format!("{command} completed (exit code {code})"),
        None => format!("{command} completed"),
    };
    let status = if failed { "failed" } else { "completed" };
    format!(
        "<task-notification>\n<task-id>{id}</task-id>\n<status>{status}</status>\n<summary>{summary}</summary>\n<result>\n{result}\n</result>\n</task-notification>"
    )
}

/// CDXC:SessionChat 2026-10-23 WHY:
/// A command that outlives its `WaitMsBeforeAsync` becomes a background task, and agy tells the model to "update the user with a short message (that you have launched the command and will wait for it to finish) and end the turn"; when the task ends, agy injects a `SYSTEM_MESSAGE` naming it (`Task id "<id>" finished with result: …`) and runs the model again. That "will wait" reply is prose without tool calls, the shape the lifecycle decoder reads as the turn's end, so the chat folded the turn into "Worked" seconds in and the real answer arrived minutes later outside it (GitHub #271). The mirror follows the turn's launched tasks and marks prose written while one is still running `awaitsBackgroundTasks`, which the decoder does not read as an end. A new prompt starts the count again, so a task agy never reports back on holds at most one turn open. 2026-10-25: a task's end is read from any step that carries agy's system message, not only from a `SYSTEM` step, because agy can merge the message into another step; and each end becomes a `task` row the chat draws as a "Background command" call (Q550).
/// SEE-ALSO: server/src/agent_hooks/event_mapping.rs (`antigravity_stop_awaits_background_work`, the same wait seen from agy's Stop hook).
#[derive(Default)]
struct BackgroundTasks {
    running: Vec<String>,
    /// What each launched task runs, by id, for the row that reports its end.
    descriptions: HashMap<String, String>,
    /// The newest planner step's calls still waiting for their result, oldest first: a
    /// `run_command`'s own one-line summary, which names the task it may launch.
    pending_calls: VecDeque<Option<String>>,
    reported: HashSet<String>,
}

impl BackgroundTasks {
    /// The rows for the background tasks whose end `record` carries, drawn before the step's own
    /// rows. A step can report several, and a `SYSTEM` step is nothing else. The model's own text
    /// is never read for ends: what it holds is an echo of a message agy logs as its own step.
    fn end_rows(&mut self, record: &Map<String, Value>) -> Vec<Value> {
        let source = record.get("source").and_then(Value::as_str);
        if source == Some("MODEL")
            && record.get("type").and_then(Value::as_str) == Some("PLANNER_RESPONSE")
        {
            return Vec::new();
        }
        let mut system_messages = Vec::new();
        for key in ["content", "thinking"] {
            let Some(text) = extract_string(record.get(key)) else {
                continue;
            };
            let (rest, bodies) = split_harness_envelopes(&text);
            system_messages.extend(bodies);
            // A `SYSTEM` step without the envelope is the message itself.
            if source == Some("SYSTEM") && !rest.is_empty() {
                system_messages.push(rest);
            }
        }
        let mut rows = Vec::new();
        for message in system_messages {
            if message.contains(BACKGROUND_TASKS_STOPPED) {
                self.running.clear();
            }
            // A `schedule` timer is a background task too; it ends by sending its prompt as a
            // message of its own (`sender=<task id> … content=<prompt>`), never as a finished task.
            if let Some(sender) = message
                .split_whitespace()
                .find_map(|word| word.strip_prefix(BACKGROUND_TASK_SENDER))
            {
                self.running.retain(|running| running != sender);
            }
            for end in task_ends(&message) {
                self.running.retain(|running| *running != end.id);
                if !self.reported.insert(end.id.clone()) {
                    continue;
                }
                let text = task_notification_text(
                    &end.id,
                    self.descriptions.get(&end.id).map(String::as_str),
                    &end.result,
                );
                rows.push((text, rows.len()));
            }
        }
        rows.into_iter()
            .filter_map(|(text, index)| {
                step_row(
                    record,
                    "task",
                    Map::from_iter([
                        ("text".into(), Value::from(text)),
                        ("taskIndex".into(), Value::from(index)),
                    ]),
                )
            })
            .collect()
    }

    /// Follows the turn's prompts, its calls and the tasks they launch.
    fn observe(&mut self, record: &Map<String, Value>) {
        let source = record.get("source").and_then(Value::as_str);
        let step_type = record.get("type").and_then(Value::as_str);
        match (source, step_type) {
            (Some("USER_EXPLICIT"), Some("USER_INPUT")) => {
                self.running.clear();
                self.pending_calls.clear();
            }
            (Some("MODEL"), Some("PLANNER_RESPONSE")) => {
                self.pending_calls = antigravity_tool_calls(record)
                    .iter()
                    .map(|call| {
                        (call["name"] == "run_command").then(|| {
                            let args = &call["args"];
                            extract_string(args.get("toolSummary"))
                                .or_else(|| extract_string(args.get("CommandLine")))
                        })?
                    })
                    .collect();
            }
            (Some("MODEL"), _) => {
                let call = self.pending_calls.pop_front().flatten();
                // A sub-agent reports back with a message of its own (`sender=<child>`), and agy runs
                // the lead again then, so the lead's "it will report back" prose is not its turn's end.
                if let Some(child) = record
                    .get("content")
                    .and_then(Value::as_str)
                    .and_then(spawned_subagent_id)
                {
                    if !self.running.contains(&child) {
                        self.running.push(child);
                    }
                    return;
                }
                // A launch is a call still running; a finished read that shows the same sentence
                // (an older agy transcript) launched nothing.
                if record.get("status").and_then(Value::as_str) != Some("RUNNING") {
                    return;
                }
                let Some(content) = record.get("content").and_then(Value::as_str) else {
                    return;
                };
                let Some(start) = content.find(BACKGROUND_TASK_LAUNCH) else {
                    return;
                };
                let id: String = content[start + BACKGROUND_TASK_LAUNCH.len()..]
                    .chars()
                    .take_while(|ch| !ch.is_whitespace())
                    .collect();
                if id.is_empty() {
                    return;
                }
                let description = call.or_else(|| {
                    content.lines().find_map(|line| {
                        line.strip_prefix(BACKGROUND_TASK_DESCRIPTION)
                            .map(|description| description.trim().to_string())
                            .filter(|description| !description.is_empty())
                    })
                });
                if let Some(description) = description {
                    self.descriptions.insert(id.clone(), description);
                }
                if !self.running.contains(&id) {
                    self.running.push(id);
                }
            }
            _ => {}
        }
    }

    fn any_running(&self) -> bool {
        !self.running.is_empty()
    }
}

/// The pictures a prompt carried, as the absolute paths of agy's own copies.
///
/// CDXC:SessionChat 2026-11-24 WHY:
/// agy keeps a prompt's pictures out of its text: the step's `media` lists each one (`mime_type`, and `uri`, the path of the copy it saved under `brain/<id>/.user_uploaded/`). The mirror kept only the text, so a picture sent from the chat vanished from the message once the transcript row replaced the local echo (found testing Native Antigravity on Linux).
fn antigravity_user_images(record: &Map<String, Value>) -> Vec<String> {
    antigravity_media(record, "image/")
}

/// The files of one kind a step's `media` lists, as absolute paths.
fn antigravity_media(record: &Map<String, Value>, kind: &str) -> Vec<String> {
    let Some(Value::Array(media)) = record.get("media") else {
        return Vec::new();
    };
    media
        .iter()
        .filter_map(Value::as_object)
        .filter(|item| {
            item.get("mime_type")
                .and_then(Value::as_str)
                .is_some_and(|mime| mime.starts_with(kind))
        })
        .filter_map(|item| extract_string(item.get("uri")))
        .map(|uri| {
            uri.strip_prefix("file://")
                .map(str::to_string)
                .unwrap_or(uri)
        })
        .filter(|path| Path::new(path).is_absolute())
        .collect()
}

/// One mirror row for a step: its index, part and time, plus `extra`.
fn step_row(record: &Map<String, Value>, part: &str, extra: Map<String, Value>) -> Option<Value> {
    let step_index = record.get("step_index").and_then(Value::as_u64)?;
    let mut row = Map::new();
    row.insert("stepIndex".into(), Value::from(step_index));
    row.insert("part".into(), Value::from(part));
    row.insert(
        "createdAt".into(),
        record.get("created_at").cloned().unwrap_or(Value::Null),
    );
    row.extend(extra);
    Some(Value::Object(row))
}

/// Mirror rows for one raw step, in display order.
///
/// CDXC:SessionChat 2026-10-25 DECISION: User, reporting a regression in agy's chat ("I no longer have a little chat bubble that says how many tool calls, and I can click on it to see those calls. Those are now hidden behind all the thinking"), picked Q549 A: agy's thinking is a thinking row like every other agent's, drawn as the slim "Thought" line with the calls it made listed below it, and opening on click. Supersedes the 2026-09-03 choice to mirror it as the assistant's own text (`narration: true`), which the chat drew as a heading that hid the calls after it.
fn mirror_rows_for_step(
    record: &Map<String, Value>,
    awaits_background_tasks: bool,
    ends_compact_turn: bool,
) -> Vec<Value> {
    let source = record
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let step_type = record
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let row = |part: &str, extra: Map<String, Value>| step_row(record, part, extra);
    match (source, step_type) {
        ("USER_EXPLICIT", "USER_INPUT") => {
            let text = step_text(record, "content")
                .map(|content| antigravity_user_text(&content))
                .filter(|text| !text.is_empty());
            let images = antigravity_user_images(record);
            if text.is_none() && images.is_empty() {
                return Vec::new();
            }
            let mut extra = Map::new();
            if let Some(text) = text {
                extra.insert("text".into(), Value::from(text));
            }
            if !images.is_empty() {
                extra.insert("images".into(), Value::from(images));
            }
            row("user", extra).into_iter().collect()
        }
        ("MODEL", "PLANNER_RESPONSE") => {
            let mut rows = Vec::new();
            if let Some(thinking) = step_text(record, "thinking")
                .filter(|text| !text.trim().is_empty() && !is_placeholder_thinking(text))
            {
                rows.extend(row(
                    "reasoning",
                    Map::from_iter([("text".into(), Value::from(thinking))]),
                ));
            }
            let tool_calls = antigravity_tool_calls(record);
            let text = step_text(record, "content")
                .map(|text| strip_leaked_user_request_tail(&text))
                .filter(|text| !text.trim().is_empty());
            if text.is_some() || !tool_calls.is_empty() {
                let mut extra = Map::new();
                if let Some(text) = text {
                    extra.insert("text".into(), Value::from(text));
                }
                if !tool_calls.is_empty() {
                    extra.insert("toolCalls".into(), Value::Array(tool_calls));
                } else if awaits_background_tasks {
                    extra.insert("awaitsBackgroundTasks".into(), Value::Bool(true));
                }
                rows.extend(row("assistant", extra));
            }
            rows
        }
        ("MODEL", tool_type) => {
            let Some(content) = step_text(record, "content") else {
                return Vec::new();
            };
            let mut output = antigravity_tool_output(&content);
            if let Some(child) = spawned_subagent_id(&output) {
                output.push_str(&format!("\n\nagentId: {child}"));
            }
            let mut extra = Map::from_iter([
                ("toolType".into(), Value::from(tool_type)),
                ("text".into(), Value::from(output.clone())),
            ]);
            // agy 1.4.7 marks a call that could not run (`file does not exist`) with an ERROR
            // status and an `error` field.
            let step_failed = record.get("status").and_then(Value::as_str) == Some("ERROR")
                || record.get("error").is_some_and(|error| !error.is_null());
            if step_failed || antigravity_tool_output_is_error(&output) {
                extra.insert("isError".into(), Value::Bool(true));
            }
            let sounds = antigravity_media(record, "audio/");
            if !sounds.is_empty() {
                extra.insert("sounds".into(), Value::from(sounds));
            }
            row("tool", extra).into_iter().collect()
        }
        // CDXC:SessionChat 2026-11-24 WHY: agy compacts (`/compact`, or on its own near the
        // context limit) by writing a CHECKPOINT step holding the summary ("# Resuming from a
        // compaction"). The mirror dropped it as bookkeeping, so a `/compact` showed nothing after
        // the prompt and its turn never read as finished. It becomes the "Context compacted" row
        // Codex, Copilot and Hermes chats show, and ends the turn when it answers a `/compact`.
        ("SYSTEM", "CHECKPOINT") => {
            let mut extra = Map::new();
            if ends_compact_turn {
                extra.insert("endsTurn".into(), Value::Bool(true));
            }
            row("compaction", extra).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// CDXC:SessionChat 2026-11-24 WHY:
/// agy (1.5.15) writes this sentence as a step's thinking when it has none to show, and the chat drew it as a "Thought" row on most turns, saying nothing. Only the exact sentence is dropped; real thinking that starts the same way stays.
const ANTIGRAVITY_PLACEHOLDER_THINKING: &[&str] = &["I'm thinking through how to approach this."];

fn is_placeholder_thinking(text: &str) -> bool {
    let text = text.trim();
    ANTIGRAVITY_PLACEHOLDER_THINKING
        .iter()
        .any(|placeholder| text == *placeholder)
}

/// Whether a user step is agy's `/compact`, whose turn ends at the compaction with no reply.
fn is_compact_command(record: &Map<String, Value>) -> bool {
    step_text(record, "content")
        .map(|content| antigravity_user_text(&content))
        .is_some_and(|text| text.trim() == "/compact")
}

/// The row that closes a turn agy ended with an error (session_chat_antigravity_turn_error.rs).
fn error_row(error: &StepError) -> Value {
    json!({
        "stepIndex": error.step_index,
        "part": "error",
        "createdAt": error.at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        "text": error.closing_text(),
        "usageLimit": error.is_usage_limit(),
    })
}

/// Context tokens used by an Antigravity `PLANNER_RESPONSE` step (same formula as
/// `session_chat_antigravity_status.rs`), returning `(input_plus_cache, total_with_output)`.
fn step_token_counts(record: &Map<String, Value>) -> Option<(u64, u64)> {
    let count = |key: &str| record.get(key).and_then(Value::as_u64).unwrap_or(0);
    let input = count("input_tokens") + count("cache_read_tokens");
    let total = input + count("output_tokens");
    (total > 0).then_some((input, total))
}

/// Turns a conversation's steps into the mirror's rows, going on where it stopped when the log
/// gained steps. Only complete lines are read: the CLI appends a step in one write, but a torn
/// tail would otherwise be mirrored as a parse failure and never revisited.
#[derive(Default)]
struct MirrorRows {
    background_tasks: BackgroundTasks,
    /// A `/compact` waiting for its compaction: no model step has answered it yet.
    compact_pending: bool,
    /// CDXC:SessionChat 2026-11-28 WHY: a sub-agent's log opens with the task its parent sent it, as a
    /// message (`SYSTEM` step, `sender=<parent>`) rather than a prompt, so its viewer started at the
    /// child's first tool call with no task. A conversation whose first step is such a message is a
    /// sub-agent; that sender's messages are its prompts and become user rows.
    parent: Option<String>,
    /// How many of the conversation's errors have found their place among the steps.
    errors_placed: usize,
    /// The context's size at the newest model step since the last compaction.
    last_total_tokens: Option<u64>,
    /// A compaction row waits for the size the next model step reports (`tokensAfter`), so the
    /// rows written so far are not final.
    compaction_unmeasured: bool,
}

impl MirrorRows {
    /// The rows of `steps`, whole lines of the log.
    fn of_steps(&mut self, steps: &[u8], errors: &[StepError]) -> Vec<u8> {
        let mut out_rows: Vec<Value> = Vec::new();
        let mut pending_compactions: Vec<usize> = Vec::new();
        for line in String::from_utf8_lossy(steps).lines() {
            if line.trim().is_empty() {
                continue;
            }
            let Some(record) = parse_json_object(line) else {
                continue;
            };
            // Track pre-compaction context size and backfill `tokensAfter` on any preceding
            // CHECKPOINT compaction row once the next model step reports its real post-compact input
            // size (CDXC:Coordinators 2026-12-27 Q1135 RT-5).
            if let Some((input_tokens, total_tokens)) = step_token_counts(&record) {
                let after = if input_tokens > 0 {
                    input_tokens
                } else {
                    total_tokens
                };
                for idx in pending_compactions.drain(..) {
                    if let Some(obj) = out_rows.get_mut(idx).and_then(Value::as_object_mut) {
                        obj.insert("tokensAfter".into(), Value::from(after));
                    }
                }
                self.last_total_tokens = Some(total_tokens);
            }
            let step_index = record.get("step_index").and_then(Value::as_u64);
            // An error the model went on from did not end the turn, so it is no row of the chat.
            let model_went_on = record.get("source").and_then(Value::as_str) == Some("MODEL");
            while let Some(error) = errors
                .get(self.errors_placed)
                .filter(|error| step_index.is_some_and(|at| error.step_index < at))
            {
                self.errors_placed += 1;
                if !model_went_on {
                    out_rows.push(error_row(error));
                }
            }
            // A task that ended in this step no longer holds the step's own prose open.
            let mut rows = self.background_tasks.end_rows(&record);
            if let Some((sender, text)) = conversation_message(&record) {
                if self.parent.is_none() && step_index == Some(0) {
                    self.parent = Some(sender.clone());
                }
                if self.parent.as_deref() == Some(sender.as_str()) {
                    rows.extend(step_row(
                        &record,
                        "user",
                        Map::from_iter([("text".into(), Value::from(text))]),
                    ));
                }
            }
            let is_checkpoint = record.get("source").and_then(Value::as_str) == Some("SYSTEM")
                && record.get("type").and_then(Value::as_str) == Some("CHECKPOINT");
            rows.extend(mirror_rows_for_step(
                &record,
                self.background_tasks.any_running(),
                self.compact_pending,
            ));
            self.background_tasks.observe(&record);
            match (
                record.get("source").and_then(Value::as_str),
                record.get("type").and_then(Value::as_str),
            ) {
                (Some("USER_EXPLICIT"), Some("USER_INPUT")) => {
                    self.compact_pending = is_compact_command(&record)
                }
                (Some("MODEL"), _) | (Some("SYSTEM"), Some("CHECKPOINT")) => {
                    self.compact_pending = false
                }
                _ => {}
            }
            for mut row in rows {
                if is_checkpoint && row.get("part").and_then(Value::as_str) == Some("compaction") {
                    if let Some(before) = self.last_total_tokens.take() {
                        if let Some(obj) = row.as_object_mut() {
                            obj.insert("tokensBefore".into(), Value::from(before));
                        }
                    }
                    pending_compactions.push(out_rows.len());
                }
                out_rows.push(row);
            }
        }
        self.compaction_unmeasured = !pending_compactions.is_empty();
        let mut out = Vec::with_capacity(steps.len());
        for row in &out_rows {
            push_row(&mut out, row);
        }
        out
    }

    /// The errors after the last step, which end the chat until another step follows.
    fn errors_after(&self, errors: &[StepError]) -> Vec<u8> {
        let mut out = Vec::new();
        for error in errors.iter().skip(self.errors_placed) {
            push_row(&mut out, &error_row(error));
        }
        out
    }
}

fn push_row(out: &mut Vec<u8>, row: &Value) {
    if let Ok(serialized) = serde_json::to_vec(row) {
        out.extend_from_slice(&serialized);
        out.push(b'\n');
    }
}

/* ------------------------------------------------------------ sync */

#[derive(Default)]
struct AntigravityMirrorState {
    raw_path: Option<PathBuf>,
    raw_len: u64,
    raw_modified: Option<std::time::SystemTime>,
    /// The database `errors` were read from.
    database: Option<Stamp>,
    errors: Vec<StepError>,
    /// Where the log was read to, and what the mirror's next rows depend on there.
    log: ReadOn,
    rows: MirrorRows,
    output_len: usize,
    output_hash: DefaultHasher,
}

static MIRROR_STATES: Mutex<
    Option<HashMap<String, std::sync::Arc<Mutex<AntigravityMirrorState>>>>,
> = Mutex::new(None);

fn session_mirror_state(session_id: &str) -> Option<std::sync::Arc<Mutex<AntigravityMirrorState>>> {
    let mut guard = MIRROR_STATES.lock().ok()?;
    let states = guard.get_or_insert_with(HashMap::new);
    Some(
        states
            .entry(session_id.to_string())
            .or_insert_with(|| std::sync::Arc::new(Mutex::new(AntigravityMirrorState::default())))
            .clone(),
    )
}

/// Row by row, so rows added later give the hash the whole mirror has.
fn hash_rows(hasher: &mut DefaultHasher, rows: &[u8]) {
    for row in rows.split_inclusive(|byte| *byte == b'\n') {
        hasher.write(row);
    }
}

/// Append when the new output extends the old byte-for-byte; otherwise write
/// a temp file and rename it over the mirror so the follower's inode check
/// reports `content_replaced` instead of reading a half-written file.
fn write_mirror(
    mirror_path: &Path,
    output: &[u8],
    state: &AntigravityMirrorState,
    mirror_exists: bool,
) -> Option<()> {
    fs::create_dir_all(mirror_path.parent()?).ok()?;
    let pure_append =
        mirror_exists && state.output_len > 0 && output.len() >= state.output_len && {
            let mut known = DefaultHasher::new();
            hash_rows(&mut known, &output[..state.output_len]);
            known.finish() == state.output_hash.finish()
        };
    if pure_append {
        if output.len() > state.output_len {
            let mut file = fs::OpenOptions::new().append(true).open(mirror_path).ok()?;
            file.write_all(&output[state.output_len..]).ok()?;
        }
        return Some(());
    }
    let temp_path = mirror_path.with_extension("jsonl.tmp");
    let mut file = fs::File::create(&temp_path).ok()?;
    file.write_all(output).ok()?;
    file.flush().ok()?;
    drop(file);
    fs::rename(&temp_path, mirror_path).ok()
}

/// CDXC:ServerDaemon 2026-12-16 DECISION (Q1712):
/// Inactive `antigravity-chat-mirror` `.jsonl` files older than 7 days are gzip-compressed in
/// place to `.jsonl.gz` during the daily storage sweep and transparently decompressed when read.
const MIRROR_GZIP_MIN_AGE: Duration =
    Duration::from_secs(7 * crate::storage_cleanup::DAY.as_secs());

fn compressed_mirror_path(mirror_path: &Path) -> PathBuf {
    let mut os = mirror_path.as_os_str().to_os_string();
    os.push(".gz");
    PathBuf::from(os)
}

fn decompress_mirror(gz_path: &Path, mirror_path: &Path) -> io::Result<()> {
    let temp_path = mirror_path.with_extension(format!("jsonl.tmp-{}", std::process::id()));
    let result = (|| {
        let mut decoder = GzDecoder::new(BufReader::new(File::open(gz_path)?));
        let mut output = BufWriter::new(File::create(&temp_path)?);
        io::copy(&mut decoder, &mut output)?;
        output.flush()?;
        drop(output);
        fs::rename(&temp_path, mirror_path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

/// Compresses inactive `antigravity-chat-mirror/<id>.jsonl` files older than
/// [`MIRROR_GZIP_MIN_AGE`] to `<id>.jsonl.gz`, preserving mtime and reporting net bytes saved.
pub(crate) fn compress_inactive_mirrors(
    gxserver_state_dir: &Path,
    now: SystemTime,
) -> crate::storage_cleanup::Tally {
    use crate::storage_cleanup::{is_older, remove_file, Since, Tally, DAY};
    let dir = gxserver_state_dir.join("antigravity-chat-mirror");
    let mut tally = Tally::default();
    let Ok(entries) = fs::read_dir(&dir) else {
        return tally;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains(".tmp") {
            if let Ok(metadata) = fs::symlink_metadata(&path) {
                if metadata.is_file() && is_older(&metadata, Since::Modified, DAY, now) {
                    remove_file(&path, &metadata, &mut tally);
                }
            }
            continue;
        }
        let Some(session_id) = name
            .strip_suffix(".jsonl")
            .filter(|id| is_safe_antigravity_session_id(id))
        else {
            continue;
        };
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || !is_older(&metadata, Since::Modified, MIRROR_GZIP_MIN_AGE, now) {
            continue;
        }
        let Some(state_lock) = session_mirror_state(session_id) else {
            continue;
        };
        let Ok(mut state) = state_lock.lock() else {
            continue;
        };
        // Re-check under the per-session mirror lock so an active sync cannot race with compression.
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !metadata.is_file() || !is_older(&metadata, Since::Modified, MIRROR_GZIP_MIN_AGE, now) {
            continue;
        }
        let plain_len = metadata.len();
        let modified = metadata.modified().ok();
        let gz_path = compressed_mirror_path(&path);
        let temp_path = dir.join(format!("{session_id}.jsonl.gz.tmp-{}", std::process::id()));
        let compressed = (|| -> io::Result<u64> {
            let mut input = BufReader::new(File::open(&path)?);
            let output_file = File::create(&temp_path)?;
            let mut encoder = GzEncoder::new(BufWriter::new(output_file), Compression::default());
            io::copy(&mut input, &mut encoder)?;
            let mut buffered = encoder.finish()?;
            buffered.flush()?;
            let output_file = buffered.into_inner().map_err(io::Error::other)?;
            if let Some(mtime) = modified {
                let _ = output_file.set_modified(mtime);
            }
            drop(output_file);
            fs::rename(&temp_path, &gz_path)?;
            Ok(fs::metadata(&gz_path).map_or(0, |meta| meta.len()))
        })();
        match compressed {
            Ok(gz_len) => {
                if fs::remove_file(&path).is_ok() {
                    state.output_len = 0;
                    tally.files += 1;
                    tally.bytes += plain_len.saturating_sub(gz_len);
                }
            }
            Err(_) => {
                let _ = fs::remove_file(&temp_path);
            }
        }
    }
    tally
}

/// One sync pass for one conversation. `raw_hint` is the hook-supplied log
/// path, used when it exists so the mirror follows the file the CLI named.
fn sync_antigravity_transcript_mirror(
    session_id: &str,
    raw_hint: Option<&Path>,
) -> Option<PathBuf> {
    if !is_safe_antigravity_session_id(session_id) {
        return None;
    }
    let mirror_path = antigravity_mirror_dir().join(format!("{session_id}.jsonl"));
    let gz_path = compressed_mirror_path(&mirror_path);

    let state_lock = session_mirror_state(session_id)?;
    let mut state = state_lock.lock().ok()?;
    let raw_path = raw_hint
        .filter(|path| path.is_file())
        .map(Path::to_path_buf)
        .or_else(|| state.raw_path.clone().filter(|path| path.is_file()))
        .or_else(|| find_antigravity_transcript(session_id));
    let Some(raw_path) = raw_path else {
        // `agy` prunes `~/.gemini/antigravity-cli/brain/` after ~10-14 days, so the mirror (plain
        // or gzip-archived) may be the only readable copy left.
        if mirror_path.is_file() {
            return Some(mirror_path);
        }
        if gz_path.is_file() && decompress_mirror(&gz_path, &mirror_path).is_ok() {
            let _ = fs::remove_file(&gz_path);
            state.output_len = 0;
            return Some(mirror_path);
        }
        return None;
    };
    state.raw_path = Some(raw_path.clone());
    let raw_meta = fs::metadata(&raw_path).ok()?;
    let raw_len = raw_meta.len();
    let raw_modified = raw_meta.modified().ok();
    // A state only counts while the file it describes is still there; a wiped
    // state dir or fresh daemon always rebuilds.
    let mirror_exists = mirror_path.is_file();
    if !mirror_exists {
        state.output_len = 0;
    }
    let database = database_stamp(session_id);
    // `None` keeps the errors last read: the database is unchanged, or cannot be read now.
    let new_errors = match &database {
        None => Some(Vec::new()),
        Some(_) if state.database == database => None,
        Some(_) => step_errors(session_id),
    };
    let up_to_date = mirror_exists
        && new_errors
            .as_ref()
            .is_none_or(|errors| *errors == state.errors)
        && state.output_len > 0
        && state.raw_len == raw_len
        && state.raw_modified == raw_modified;
    if up_to_date {
        if new_errors.is_some() {
            state.database = database;
        }
        return Some(mirror_path);
    }
    // Out of the state until the mirror holds what was read, so a failed write starts over.
    let mut log = std::mem::take(&mut state.log);
    let mut rows = std::mem::take(&mut state.rows);
    let errors = new_errors.as_ref().unwrap_or(&state.errors);
    let goes_on = state.output_len > 0
        && *errors == state.errors
        && rows.errors_placed == errors.len()
        && !rows.compaction_unmeasured;
    if !goes_on {
        log = ReadOn::default();
    }
    let steps = log.lines(&raw_path).ok()?;
    if steps.from_start {
        rows = MirrorRows::default();
        let mut output = rows.of_steps(&steps.bytes, errors);
        output.extend(rows.errors_after(errors));
        write_mirror(&mirror_path, &output, &state, mirror_exists)?;
        state.output_len = output.len();
        state.output_hash = DefaultHasher::new();
        hash_rows(&mut state.output_hash, &output);
    } else {
        let added = rows.of_steps(&steps.bytes, errors);
        let known = std::mem::take(&mut state.output_len);
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&mirror_path)
            .ok()?;
        file.write_all(&added).ok()?;
        state.output_len = known + added.len();
        hash_rows(&mut state.output_hash, &added);
    }
    state.log = log;
    state.rows = rows;
    if gz_path.is_file() {
        let _ = fs::remove_file(&gz_path);
    }
    if let Some(errors) = new_errors {
        state.database = database;
        state.errors = errors;
    }
    state.raw_len = raw_len;
    state.raw_modified = raw_modified;
    Some(mirror_path)
}

/// Path-resolution entry: sync, then hand back the mirror as "the transcript".
pub fn resolve_antigravity_chat_transcript_path(
    session_id: Option<&str>,
    raw_hint: Option<&Path>,
) -> Option<PathBuf> {
    let session_id = session_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| raw_hint.and_then(session_id_from_raw_path))?;
    sync_antigravity_transcript_mirror(&session_id, raw_hint)
}

/// Steady-state entry for the follower's drain tick, which holds only the
/// already-resolved path. The stem is the conversation id by construction.
pub(crate) fn sync_antigravity_transcript_mirror_for_path(mirror_path: &Path) {
    if let Some(session_id) = mirror_path.file_stem().and_then(|stem| stem.to_str()) {
        sync_antigravity_transcript_mirror(session_id, None);
    }
}
