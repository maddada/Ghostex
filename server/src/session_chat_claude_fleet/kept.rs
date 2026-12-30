//! What `read_parent` read from a transcript, kept on disk between two starts of gxserver.
//!
//! CDXC:SessionStatus 2026-12-30 WHY:
//! It lived in memory only, so every start of gxserver read the transcript of every running Claude chat from its first byte again: 8 GB on the user's computer. Now a start reads only what was added since.
//!
//! CDXC:SessionStatus 2026-12-30 SEE-ALSO:
//! session_chat_open_questions/saved_ledger.rs keeps the open questions the same way: one file per transcript, used when it is the same file and has only grown, written at most once a minute, dropped when unused for two weeks. Anything else only means that the transcript is read from its start.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{Parent, ParentCacheEntry};
use crate::hookless_activity::ClaudeProcessStart;
use crate::session_chat::TranscriptFileVersion;
use crate::transcript_incremental::{file_number, forget_unused_files, TranscriptSeam};

/// Raise it when `read_parent_record` keeps something else from a transcript than before, or when
/// `Parent` or a type in it changes: what was kept the old way is then read again. The test
/// `what_is_kept_keeps_its_format` fails when a kept file looks different under the same number, but
/// it sees only the records of its example chat.
const FORMAT: u32 = 1;
const EVERY: Duration = Duration::from_secs(60);
const UNUSED_FOR: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// `P` is borrowed for writing and owned for reading.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Kept<P> {
    format: u32,
    /// The file's own number (`file_number`).
    file: String,
    consumed_to: u64,
    /// The bytes at the start and just before `consumed_to`, as a digest.
    seam: String,
    applied_starts: Vec<ClaudeProcessStart>,
    parent: P,
}

/// What of an entry is on disk already.
#[derive(Default)]
pub(super) struct Written {
    consumed_to: u64,
    applied_starts: Vec<ClaudeProcessStart>,
    at: Option<Instant>,
}

/// None in tests, which must not write to the user's own folder.
pub(super) fn folder() -> Option<PathBuf> {
    (!cfg!(test)).then(|| {
        crate::paths::get_gxserver_paths(None)
            .app_cache_dir
            .join("claude-fleet")
    })
}

/// When a file read at a start counts as written: up to a minute ago, another time for each chat,
/// so the running chats aren't all written again in the same second.
fn spread(transcript: &Path) -> Option<Instant> {
    let digest = Sha256::digest(transcript.as_os_str().as_encoded_bytes());
    Instant::now().checked_sub(EVERY * u32::from(digest[0]) / 256)
}

fn file_for(folder: &Path, transcript: &Path) -> PathBuf {
    let digest = Sha256::digest(transcript.as_os_str().as_encoded_bytes());
    folder.join(format!("{}.json", hex::encode(&digest[..16])))
}

/// Writes `entry` when it knows more than the file does, at most once every [`EVERY`].
pub(super) fn save(folder: Option<&Path>, transcript: &Path, entry: &mut ParentCacheEntry) {
    let Some(folder) = folder else {
        return;
    };
    let written = &entry.kept;
    if entry.consumed_to == 0
        || (entry.consumed_to == written.consumed_to
            && entry.applied_starts == written.applied_starts)
        || written.at.is_some_and(|at| at.elapsed() < EVERY)
    {
        return;
    }
    // Also after a failed write, so a full disk isn't tried again every few seconds.
    entry.kept.at = Some(Instant::now());
    let kept = Kept {
        format: FORMAT,
        file: file_number(&entry.version.identity).to_string(),
        consumed_to: entry.consumed_to,
        seam: entry.seam.digest(),
        applied_starts: entry.applied_starts.clone(),
        parent: entry.parent.as_ref(),
    };
    let Ok(bytes) = serde_json::to_vec(&kept) else {
        return;
    };
    let saved = fs::create_dir_all(folder).and_then(|_| {
        crate::accounts::hub::launch::write_private(&file_for(folder, transcript), &bytes)
    });
    if saved.is_ok() {
        entry.kept.consumed_to = entry.consumed_to;
        entry.kept.applied_starts = entry.applied_starts.clone();
    }
    static FORGOTTEN: OnceLock<()> = OnceLock::new();
    if FORGOTTEN.set(()).is_ok() {
        forget_unused_files(folder, UNUSED_FOR);
    }
}

/// What was read of `file` before, when it is still the same file and has only grown since.
pub(super) fn restore(
    folder: &Path,
    transcript: &Path,
    file: &File,
    version: &TranscriptFileVersion,
) -> Option<ParentCacheEntry> {
    let bytes = fs::read(file_for(folder, transcript)).ok()?;
    let kept: Kept<Parent> = serde_json::from_slice(&bytes).ok()?;
    if kept.format != FORMAT
        || kept.file != file_number(&version.identity)
        || kept.consumed_to > version.size
    {
        return None;
    }
    let seam = TranscriptSeam::capture(file, kept.consumed_to).ok()?;
    if seam.digest() != kept.seam {
        return None;
    }
    Some(ParentCacheEntry {
        version: TranscriptFileVersion {
            identity: version.identity.clone(),
            size: kept.consumed_to,
            // Not the file's own times: the caller reads on from here.
            mtime_ms: i128::MIN,
            ctime_ms: i128::MIN,
        },
        consumed_to: kept.consumed_to,
        seam,
        kept: Written {
            consumed_to: kept.consumed_to,
            applied_starts: kept.applied_starts.clone(),
            at: spread(transcript),
        },
        applied_starts: kept.applied_starts,
        parent: Arc::new(kept.parent),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use serde_json::{json, Value};

    use super::super::{apply_process_starts, read_parent_into};
    use super::*;
    use crate::hookless_activity::ClaudeStartSource;
    use crate::session_chat::read_transcript_file_version;

    fn at(second: u32) -> String {
        format!("2026-12-30T10:00:{second:02}.000Z")
    }

    fn call(second: u32, id: &str, name: &str, input: Value) -> Value {
        json!({"type": "assistant", "timestamp": at(second), "message": {"content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
    }

    fn result(second: u32, id: &str, result: Value) -> Value {
        json!({"type": "user", "timestamp": at(second), "message": {"content": [{"type": "tool_result", "tool_use_id": id}]}, "toolUseResult": result})
    }

    fn notice(id: &str, status: &str) -> String {
        format!("<task-notification><task-id>{id}</task-id><status>{status}</status></task-notification>")
    }

    /// Something of each kind `Parent` holds.
    fn rows() -> Vec<Value> {
        vec![
            json!({"type": "attachment", "timestamp": at(0), "attachment": {"type": "hook_success", "hookName": "SessionStart:startup"}}),
            call(
                1,
                "t1",
                "Agent",
                json!({"name": "reader", "description": "read it"}),
            ),
            result(
                2,
                "t1",
                json!({"agentId": "a1", "status": "async_launched", "description": "read it"}),
            ),
            call(
                3,
                "t2",
                "Agent",
                json!({"name": "quick", "description": "a teammate"}),
            ),
            result(
                4,
                "t2",
                json!({"status": "teammate_spawned", "agentId": "a2", "name": "quick", "teammate_id": "quick@team"}),
            ),
            call(
                5,
                "t3",
                "Bash",
                json!({"command": "sleep 600", "description": "wait", "run_in_background": true}),
            ),
            result(
                6,
                "t3",
                json!({"backgroundTaskId": "b1", "outputFile": "/tmp/b1.output"}),
            ),
            call(
                7,
                "t4",
                "Monitor",
                json!({"command": "tail -f log", "description": "watch"}),
            ),
            call(
                8,
                "t5",
                "Workflow",
                json!({"script": "export const meta = {}"}),
            ),
            result(
                9,
                "t5",
                json!({"taskType": "local_workflow", "status": "async_launched", "taskId": "w1", "runId": "r1", "workflowName": "look", "summary": "looks", "scriptPath": "/tmp/look.js"}),
            ),
            json!({"type": "queue-operation", "operation": "enqueue", "timestamp": at(10), "content": notice("w1", "completed")}),
            call(11, "t6", "TaskStop", json!({"task_id": "b9"})),
        ]
    }

    fn append(path: &Path, text: &str) {
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    fn lines(rows: &[Value]) -> String {
        rows.iter().map(|row| format!("{row}\n")).collect()
    }

    /// What gxserver knows right after a start.
    fn after_a_start(path: &Path, folder: Option<&Path>) -> Value {
        json!(*read_parent_into(&mut None, path, folder).unwrap())
    }

    fn restored(folder: &Path, path: &Path) -> Option<ParentCacheEntry> {
        let version = read_transcript_file_version(path).unwrap();
        restore(folder, path, &File::open(path).unwrap(), &version)
    }

    #[test]
    fn a_start_reads_on_and_ends_where_a_whole_read_ends() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("kept");
        let path = dir.path().join("chat.jsonl");
        let rows = rows();
        // Every place a start can fall, in the middle of a line too.
        for cut in 1..rows.len() {
            let _ = fs::remove_file(&path);
            let _ = fs::remove_dir_all(&folder);
            let half = rows[cut].to_string();
            append(&path, &lines(&rows[..cut]));
            append(&path, &half[..half.len() / 2]);
            after_a_start(&path, Some(&folder));
            assert_eq!(
                restored(&folder, &path).unwrap().consumed_to,
                lines(&rows[..cut]).len() as u64
            );
            append(&path, &format!("{}\n", &half[half.len() / 2..]));
            append(&path, &lines(&rows[cut + 1..]));
            assert_eq!(
                after_a_start(&path, Some(&folder)),
                after_a_start(&path, None),
                "started after row {cut}"
            );
        }
    }

    #[test]
    fn another_file_is_read_from_its_start() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("kept");
        let path = dir.path().join("chat.jsonl");
        let keep = || {
            let _ = fs::remove_dir_all(&folder);
            after_a_start(&path, Some(&folder));
            assert!(restored(&folder, &path).is_some());
        };
        append(&path, &lines(&rows()));
        keep();
        let text = fs::read_to_string(&path).unwrap();
        // The same length and file, other bytes; then shorter; then another file in its place.
        fs::write(&path, text.replace("b9", "b8")).unwrap();
        assert!(restored(&folder, &path).is_none(), "rewritten");
        assert_eq!(
            after_a_start(&path, Some(&folder)),
            after_a_start(&path, None)
        );
        keep();
        fs::write(&path, lines(&rows()[..4])).unwrap();
        assert!(restored(&folder, &path).is_none(), "shortened");
        assert_eq!(
            after_a_start(&path, Some(&folder)),
            after_a_start(&path, None)
        );
        keep();
        let other = dir.path().join("other.jsonl");
        fs::copy(&path, &other).unwrap();
        fs::rename(&other, &path).unwrap();
        assert!(restored(&folder, &path).is_none(), "replaced");
        keep();
        // Broken and of another format.
        let file = file_for(&folder, &path);
        let kept = fs::read_to_string(&file).unwrap();
        fs::write(&file, &kept[..kept.len() / 2]).unwrap();
        assert!(restored(&folder, &path).is_none(), "cut off");
        let other = kept.replacen(&format!("\"format\":{FORMAT}"), "\"format\":0", 1);
        assert_ne!(other, kept);
        fs::write(&file, other).unwrap();
        assert!(restored(&folder, &path).is_none(), "another format");
        // Linux can give the disk another number at the next start of the computer.
        fs::write(&file, kept).unwrap();
        let mut version = read_transcript_file_version(&path).unwrap();
        version.identity = format!("another-disk:{}", file_number(&version.identity));
        let entry = restore(&folder, &path, &File::open(&path).unwrap(), &version).unwrap();
        assert_eq!(entry.version.identity, version.identity);
    }

    #[test]
    fn it_is_written_at_most_once_a_minute_and_then_complete() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("kept");
        let path = dir.path().join("chat.jsonl");
        let rows = rows();
        append(&path, &lines(&rows[..3]));
        let mut slot = None;
        read_parent_into(&mut slot, &path, Some(&folder)).unwrap();
        let first = restored(&folder, &path).unwrap().consumed_to;
        append(&path, &lines(&rows[3..]));
        read_parent_into(&mut slot, &path, Some(&folder)).unwrap();
        assert_eq!(restored(&folder, &path).unwrap().consumed_to, first);
        // The minute is over and the chat has not grown any more.
        slot.as_mut().unwrap().kept.at = Instant::now().checked_sub(EVERY);
        read_parent_into(&mut slot, &path, Some(&folder)).unwrap();
        assert_eq!(
            restored(&folder, &path).unwrap().consumed_to,
            fs::metadata(&path).unwrap().len()
        );
    }

    #[test]
    fn what_is_kept_keeps_its_format() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("kept");
        let path = dir.path().join("chat.jsonl");
        append(&path, &lines(&rows()));
        let mut slot = None;
        read_parent_into(&mut slot, &path, None).unwrap();
        let mut entry = slot.unwrap();
        let start = |second, source| ClaudeProcessStart {
            at: crate::session_chat_fleet_transcript::parse_time(&at(second)).unwrap(),
            source,
        };
        entry.applied_starts = vec![
            start(0, ClaudeStartSource::Startup),
            start(1, ClaudeStartSource::Resume),
            start(2, ClaudeStartSource::Clear),
        ];
        // Only the clear, which leaves the shells alone.
        apply_process_starts(
            Arc::make_mut(&mut entry.parent),
            &entry.applied_starts[2..],
            i64::MAX,
        );
        // Left out of the file while empty, so the example has to have them.
        let child = Arc::make_mut(&mut entry.parent)
            .children
            .get_mut("a1")
            .unwrap();
        child.model.model = Some("claude-opus-5-6".to_string());
        child.model.effort = Some("high".to_string());
        save(Some(&folder), &path, &mut entry);
        let bytes = fs::read(file_for(&folder, &path)).unwrap();
        let mut kept: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(kept["parent"], json!(*entry.parent));
        assert_eq!(
            json!(restored(&folder, &path).unwrap().applied_starts),
            kept["appliedStarts"]
        );
        kept["file"] = json!("");
        crate::transcript_incremental::assert_kept_format("claude-fleet", FORMAT, &kept);
    }
}
