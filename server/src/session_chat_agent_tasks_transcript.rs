/*
CDXC:SessionChat 2026-11-10 DECISION:
User: "i see 4 tasks on this thread but it's all old work not sure why i see them still". Claude Code's
on-disk task store (`~/.claude/tasks/<session id>/<n>.json`, read by `session_chat_agent_tasks`) is not
what the CLI itself lists: after the session restarts on a new process the CLI starts with an EMPTY list
(TaskList says "No tasks found", TaskUpdate says "Task not found") while the old `<n>.json` files stay on
disk forever, so the pill kept showing a release's four tasks two days later.

The transcript is the one place that records what the CLI answered, so the disk reading is filtered by it.
Replayed in order over the transcript, these decide which disk tasks the pill still shows:
  - a `SessionStart:resume` or `SessionStart:startup` hook row (the process restarted; `compact` is NOT a
    restart, the list survives it): every task is dropped until a later call names it again;
  - a TaskList answered "No tasks found": every task is dropped;
  - a TaskList that names tasks (`#7 [pending] ...`): exactly those stay;
  - a TaskUpdate or TaskGet answered "Task not found", or a TaskUpdate that deleted the task: that task
    is dropped;
  - a TaskCreate, TaskUpdate or TaskGet the CLI accepted: that task stays (or comes back).
A transcript with none of these rows (Claude without Ghostex's hooks, a brand new session, a transcript we
cannot read) leaves the disk reading untouched. The restart marker is the SessionStart hook row Ghostex
installs; the transcript carries no other restart row (no init row is written to it).

The transcript can be a gigabyte, so only its last `WINDOW_BYTES` are read the first time and every later
reading continues from where the last one stopped.
*/

use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use crate::session_chat::{read_transcript_file_version, TranscriptFileVersion};
use crate::transcript_incremental::{
    adaptive_buf_reader_capacity, read_bounded_jsonl_line, BoundedLine, PathSlots, TranscriptSeam,
};

/// How far back the first reading of a transcript looks.
const WINDOW_BYTES: u64 = 16 * 1024 * 1024;
/// A line longer than this is not a hook row or a short task call; it is skipped unparsed.
const MAX_LINE_BYTES: usize = 2 * 1024 * 1024;
/// Task calls waiting for their answer, per transcript.
const MAX_PENDING_CALLS: usize = 128;
/// Transcripts remembered at once.
///
/// CDXC:SessionChat 2026-12-28 WHY:
/// Previously 32 with `replays.clear()` while holding a single global mutex across disk I/O: with
/// >32 open Claude sessions, every sweep wiped all 32 entries and re-read 16 MiB per transcript
/// (W130, Refs #2587). Per-path LRU slots serialize readers per transcript, stat before opening,
/// and verify head+tail seams so unchanged files do zero I/O and appends read only new bytes.
const MAX_REMEMBERED: usize = 1024;

/// What the replay concluded, applied to the disk reading with `keeps`.
#[derive(Clone, Debug, Default)]
pub(crate) struct TaskEvidence {
    /// Set by a restart or an empty/named TaskList: only `named` tasks stay.
    drop_all: bool,
    /// Tasks a call named since `drop_all` was set.
    named: BTreeSet<String>,
    /// Tasks the CLI said it does not have.
    gone: BTreeSet<String>,
}

impl TaskEvidence {
    pub(crate) fn keeps(&self, id: &str) -> bool {
        (!self.drop_all || self.named.contains(id)) && !self.gone.contains(id)
    }

    fn drop_everything(&mut self) {
        self.drop_all = true;
        self.named.clear();
        self.gone.clear();
    }

    fn keep_only(&mut self, ids: BTreeSet<String>) {
        self.drop_all = true;
        self.named = ids;
        self.gone.clear();
    }

    fn name(&mut self, id: &str) {
        self.gone.remove(id);
        self.named.insert(id.to_string());
    }

    fn drop_one(&mut self, id: &str) {
        self.named.remove(id);
        self.gone.insert(id.to_string());
    }
}

#[derive(Clone)]
struct Replay {
    version: TranscriptFileVersion,
    len_seen: u64,
    seam: TranscriptSeam,
    evidence: TaskEvidence,
    /// `tool_use` id -> (tool name, the task id the call was about, whether it deleted it).
    pending: HashMap<String, (String, Option<String>, bool)>,
}

type ReplaySlot = Arc<Mutex<Option<Replay>>>;

fn replay_slot(path: &Path) -> ReplaySlot {
    static SLOTS: OnceLock<Mutex<PathSlots<Option<Replay>>>> = OnceLock::new();
    SLOTS
        .get_or_init(|| Mutex::new(PathSlots::new(MAX_REMEMBERED)))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .slot(path)
}

/// The evidence the transcript holds about the CLI's task list, or `None` when it cannot be read.
pub(crate) fn read_task_evidence(transcript_path: &str) -> Option<TaskEvidence> {
    let path = Path::new(transcript_path);
    let slot = replay_slot(path);
    let mut guard = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let version = read_transcript_file_version(path).ok()?;
    if let Some(replay) = guard.as_ref() {
        if replay.version == version {
            return Some(replay.evidence.clone());
        }
    }
    let mut file = File::open(path).ok()?;
    let can_resume = guard.as_ref().is_some_and(|replay| {
        replay.version.identity == version.identity
            && replay.len_seen > 0
            && replay.len_seen <= version.size
            && replay.seam.matches(&file, replay.len_seen)
    });
    let mut replay = if can_resume {
        guard.as_ref().expect("checked above").clone()
    } else {
        Replay {
            version: version.clone(),
            len_seen: 0,
            seam: TranscriptSeam::default(),
            evidence: TaskEvidence::default(),
            pending: HashMap::new(),
        }
    };
    let len = version.size;
    let first_reading = !can_resume;
    let start = if first_reading {
        len.saturating_sub(WINDOW_BYTES)
    } else {
        replay.len_seen
    };
    if start < len {
        let remaining = len - start;
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut reader = BufReader::with_capacity(
            adaptive_buf_reader_capacity(remaining),
            file.by_ref().take(remaining),
        );
        let mut line = Vec::new();
        let mut pos = start;
        // The window began mid-line: skip its first piece up to `\n`.
        let mut skip_first = first_reading && start > 0;
        loop {
            match read_bounded_jsonl_line(&mut reader, &mut line, MAX_LINE_BYTES).ok()? {
                BoundedLine::Eof => break,
                BoundedLine::Oversized { bytes_read } => {
                    pos += bytes_read;
                    skip_first = false;
                }
                BoundedLine::Line { bytes_read } => {
                    pos += bytes_read;
                    if skip_first {
                        skip_first = false;
                        continue;
                    }
                    let trimmed = line.strip_suffix(b"\n").unwrap_or(&line);
                    replay.apply_line(trimmed);
                }
            }
        }
        replay.len_seen = if pos > start { pos } else { replay.len_seen };
        replay.seam = TranscriptSeam::capture(&file, replay.len_seen).ok()?;
    }
    replay.version = version;
    let evidence = replay.evidence.clone();
    *guard = Some(replay);
    Some(evidence)
}

impl Replay {
    fn apply_line(&mut self, line: &[u8]) {
        if line.is_empty() || line.len() > MAX_LINE_BYTES {
            return;
        }
        let has = |needle: &[u8]| line.windows(needle.len()).any(|window| window == needle);
        let is_restart = has(b"\"hookName\":\"SessionStart:resume\"")
            || has(b"\"hookName\":\"SessionStart:startup\"");
        if !is_restart && !has(b"\"Task") && !has(b"\"tool_result\"") {
            return;
        }
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if is_restart {
            if row.get("type").and_then(Value::as_str) == Some("attachment") {
                self.evidence.drop_everything();
                self.pending.clear();
            }
            return;
        }
        // The `api-request-*` rows repeat the same messages as the rows around them.
        if !matches!(
            row.get("type").and_then(Value::as_str),
            Some("assistant") | Some("user")
        ) {
            return;
        }
        let Some(blocks) = row
            .get("message")
            .and_then(|message| message.get("content"))
            .and_then(Value::as_array)
        else {
            return;
        };
        for block in blocks {
            match block.get("type").and_then(Value::as_str) {
                Some("tool_use") => self.note_call(block),
                Some("tool_result") => self.note_answer(block),
                _ => {}
            }
        }
    }

    fn note_call(&mut self, block: &Value) {
        let (Some(id), Some(name)) = (
            block.get("id").and_then(Value::as_str),
            block.get("name").and_then(Value::as_str),
        ) else {
            return;
        };
        if !matches!(name, "TaskCreate" | "TaskUpdate" | "TaskGet" | "TaskList") {
            return;
        }
        let input = block.get("input");
        let task_id = input
            .and_then(|input| input.get("taskId"))
            .and_then(|task_id| match task_id {
                Value::String(task_id) => Some(task_id.trim().to_string()),
                Value::Number(task_id) => Some(task_id.to_string()),
                _ => None,
            })
            .filter(|task_id| !task_id.is_empty());
        let deletes = input
            .and_then(|input| input.get("status"))
            .and_then(Value::as_str)
            == Some("deleted");
        if self.pending.len() >= MAX_PENDING_CALLS {
            self.pending.clear();
        }
        self.pending
            .insert(id.to_string(), (name.to_string(), task_id, deletes));
    }

    fn note_answer(&mut self, block: &Value) {
        let Some(call_id) = block.get("tool_use_id").and_then(Value::as_str) else {
            return;
        };
        let Some((name, task_id, deletes)) = self.pending.remove(call_id) else {
            return;
        };
        if block.get("is_error").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let text = answer_text(block.get("content"));
        let text = text.trim();
        let not_found = text.eq_ignore_ascii_case("task not found");
        match name.as_str() {
            "TaskList" => {
                if text.eq_ignore_ascii_case("no tasks found") {
                    self.evidence.drop_everything();
                } else {
                    let ids = listed_task_ids(text);
                    // A list we cannot read names nothing; it proves nothing either way.
                    if !ids.is_empty() {
                        self.evidence.keep_only(ids);
                    }
                }
            }
            "TaskCreate" => {
                if let Some(id) = created_task_id(text) {
                    self.evidence.name(&id);
                }
            }
            "TaskUpdate" | "TaskGet" => {
                let Some(task_id) = task_id else {
                    return;
                };
                if not_found || (name == "TaskUpdate" && deletes) {
                    self.evidence.drop_one(&task_id);
                } else if !text.is_empty() {
                    self.evidence.name(&task_id);
                }
            }
            _ => {}
        }
    }
}

/// A tool answer is a string or a list of `{ "type": "text", "text": ... }` blocks.
fn answer_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// "Task #11 created successfully: ..." -> "11".
fn created_task_id(text: &str) -> Option<String> {
    let digits: String = text
        .strip_prefix("Task #")?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    (!digits.is_empty()).then_some(digits)
}

/// The ids a TaskList answer names: one `#<id> [status] subject` line per task.
fn listed_task_ids(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let digits: String = line
                .trim_start()
                .strip_prefix('#')?
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            (!digits.is_empty()).then_some(digits)
        })
        .collect()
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

    fn task_create(call_id: &str, task_num: u32) -> String {
        format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"{call_id}\",\"name\":\"TaskCreate\",\"input\":{{\"subject\":\"demo\"}}}}]}}}}\n\
             {{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{call_id}\",\"content\":\"Task #{task_num} created successfully\"}}]}}}}\n"
        )
    }

    #[test]
    fn task_evidence_handles_over_32_files_append_partial_utf8_rewrite_swap_and_rewind() {
        let dir = tempfile::tempdir().expect("tempdir");
        let restart =
            "{\"type\":\"attachment\",\"attachment\":{\"hookName\":\"SessionStart:resume\"}}\n";
        let mut paths = Vec::new();
        for idx in 0..48usize {
            let path = dir.path().join(format!("tasks-{idx:02}.jsonl"));
            std::fs::write(
                &path,
                format!("{restart}{}", task_create("c1", idx as u32 + 1)),
            )
            .unwrap();
            let ev = read_task_evidence(path.to_str().unwrap()).unwrap();
            assert!(ev.keeps(&(idx + 1).to_string()));
            assert!(!ev.keeps("999"));
            paths.push(path);
        }
        // Re-read all 48 (> old MAX_REMEMBERED=32) cleanly.
        for (idx, path) in paths.iter().enumerate() {
            let ev = read_task_evidence(path.to_str().unwrap()).unwrap();
            assert!(ev.keeps(&(idx + 1).to_string()));
        }

        let target = &paths[0];
        bump_mtime(target, 1_798_403_000);
        assert!(read_task_evidence(target.to_str().unwrap())
            .unwrap()
            .keeps("1"));

        // Partial UTF-8 line write followed by completion adds task #42.
        let create_42 = format!(
            "{{\"type\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"id\":\"c42\",\"name\":\"TaskCreate\",\"input\":{{\"subject\":\"日本語\"}}}}]}}}}\n\
             {{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"c42\",\"content\":\"Task #42 created successfully\"}}]}}}}\n"
        );
        let split = create_42.find('日').unwrap() + 1;
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(target)
                .unwrap();
            f.write_all(&create_42.as_bytes()[..split]).unwrap();
        }
        bump_mtime(target, 1_798_403_010);
        assert!(!read_task_evidence(target.to_str().unwrap())
            .unwrap()
            .keeps("42"));
        {
            let mut f = std::fs::OpenOptions::new()
                .append(true)
                .open(target)
                .unwrap();
            f.write_all(&create_42.as_bytes()[split..]).unwrap();
        }
        bump_mtime(target, 1_798_403_020);
        let ev = read_task_evidence(target.to_str().unwrap()).unwrap();
        assert!(ev.keeps("1") && ev.keeps("42"));

        // Rewind (shrink) drops task #42.
        let body_a = format!("{restart}{}", task_create("ca", 7));
        std::fs::write(target, &body_a).unwrap();
        bump_mtime(target, 1_798_403_030);
        let ev_rewound = read_task_evidence(target.to_str().unwrap()).unwrap();
        assert!(ev_rewound.keeps("7") && !ev_rewound.keeps("42"));

        // Same-size in-place rewrite caught by seam verification.
        let body_b = format!("{restart}{}", task_create("cb", 8));
        assert_eq!(body_a.len(), body_b.len());
        std::fs::write(target, &body_b).unwrap();
        bump_mtime(target, 1_798_403_040);
        let ev_rewritten = read_task_evidence(target.to_str().unwrap()).unwrap();
        assert!(ev_rewritten.keeps("8") && !ev_rewritten.keeps("7"));

        // Atomic swap (inode replacement) with equal size & mtime.
        let body_c = format!("{restart}{}", task_create("cc", 9));
        assert_eq!(body_b.len(), body_c.len());
        let tmp = dir.path().join("swap-tasks.tmp");
        std::fs::write(&tmp, &body_c).unwrap();
        bump_mtime(&tmp, 1_798_403_040);
        std::fs::rename(&tmp, target).unwrap();
        let ev_swapped = read_task_evidence(target.to_str().unwrap()).unwrap();
        assert!(ev_swapped.keeps("9") && !ev_swapped.keeps("8"));
    }
}
