//! The files behind `ghostex phone-log`: one JSON object per line, owner-only, limited in size.
//!
//! CDXC:RemoteMachines 2026-12-30 WHY:
//! There is no endpoint that reads these back. They say when and over which kind of network the
//! user's phone was used, so only a process running as the user may read them: the CLI opens the
//! files itself, and no phone, guest, extension or connected computer can ask for them.

use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde_json::{json, Map, Value};

use crate::paths::GxserverPaths;

const MAX_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// `phones.jsonl` and `phones.1.jsonl` to `phones.3.jsonl`: 32 MB at most.
const KEPT_FILES: usize = 3;
/// Records of one hand-in; the phone sends far fewer.
pub(super) const MAX_RECORDS: usize = 2_000;
const MAX_WORD: usize = 64;
const MAX_ATTRS: usize = 16;

/// The newest record held of each phone's run, by store folder, phone and run. A record at or
/// before it was stored already: the phone sends a hand-in again when its answer got lost.
type Newest = HashMap<(PathBuf, String, String), u64>;

static NEWEST: Mutex<Option<(PathBuf, Newest)>> = Mutex::new(None);

fn folder(paths: &GxserverPaths) -> PathBuf {
    paths.root_dir.join("phone-net-log")
}

fn file(folder: &Path, age: usize) -> PathBuf {
    folder.join(match age {
        0 => "phones.jsonl".to_string(),
        age => format!("phones.{age}.jsonl"),
    })
}

/// Every line kept, oldest first. A line cut short by a crash is left out.
pub(crate) fn read_all(paths: &GxserverPaths) -> Vec<Value> {
    let folder = folder(paths);
    (0..=KEPT_FILES)
        .rev()
        .filter_map(|age| fs::read(file(&folder, age)).ok())
        .flat_map(|bytes| {
            bytes
                .split(|byte| *byte == b'\n')
                .filter_map(|line| serde_json::from_slice(line).ok())
                .collect::<Vec<Value>>()
        })
        .collect()
}

fn newest_kept(paths: &GxserverPaths, folder: &Path) -> Newest {
    let mut newest = Newest::new();
    for entry in read_all(paths) {
        let (Some(device), Some(run)) = (entry["device"].as_str(), entry["run"]["id"].as_str())
        else {
            continue;
        };
        let last = entry["records"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|record| record["seq"].as_u64())
            .max()
            .unwrap_or(0);
        let held = newest
            .entry((folder.to_path_buf(), device.to_string(), run.to_string()))
            .or_default();
        *held = (*held).max(last);
    }
    newest
}

/// Stores what a phone handed in and returns the newest record now held of that run.
pub(super) fn keep_records(
    paths: &GxserverPaths,
    device: &str,
    run: &Map<String, Value>,
    clock: Value,
    records: &[Value],
    now_ms: u64,
) -> std::io::Result<u64> {
    let folder = folder(paths);
    let run_id = run["id"].as_str().unwrap_or_default().to_string();
    let mut guard = NEWEST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.as_ref().is_none_or(|(of, _)| of != &folder) {
        *guard = Some((folder.clone(), newest_kept(paths, &folder)));
    }
    let Some((_, newest)) = guard.as_mut() else {
        return Ok(0);
    };
    let key = (folder.clone(), device.to_string(), run_id);
    let held = newest.get(&key).copied().unwrap_or(0);
    let mut fresh: Vec<Value> = records
        .iter()
        .filter_map(clean_record)
        .filter(|record| record["seq"].as_u64().is_some_and(|seq| seq > held))
        .collect();
    fresh.sort_by_key(|record| record["seq"].as_u64());
    fresh.dedup_by_key(|record| record["seq"].as_u64());
    let Some(last) = fresh.last().and_then(|record| record["seq"].as_u64()) else {
        return Ok(held);
    };
    append(
        &folder,
        &json!({
            "v": 1, "at": now_ms, "device": device, "run": run, "clock": clock, "records": fresh,
        }),
    )?;
    newest.insert(key, last);
    Ok(last)
}

/// Stores one of this computer's own timings of a phone's connection.
pub(super) fn keep_timing(paths: &GxserverPaths, device: &str, timing: Value, now_ms: u64) {
    // Held so that two writers cannot rotate at once.
    let _guard = NEWEST
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = append(
        &folder(paths),
        &json!({ "v": 1, "at": now_ms, "device": device, "server": timing }),
    );
}

/// The same from a process beside the server. Only the server moves the files along, or two at once
/// could push an old one out early; until it does, a full file takes nothing from here.
pub(super) fn keep_timing_beside(paths: &GxserverPaths, timing: Value, now_ms: u64) {
    let folder = folder(paths);
    if fs::metadata(file(&folder, 0)).is_ok_and(|meta| meta.len() >= MAX_FILE_BYTES) {
        return;
    }
    let _ = append(
        &folder,
        &json!({ "v": 1, "at": now_ms, "device": "", "server": timing }),
    );
}

fn append(folder: &Path, entry: &Value) -> std::io::Result<()> {
    if !folder.exists() {
        fs::create_dir_all(folder)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
        }
    }
    let current = file(folder, 0);
    if fs::metadata(&current).is_ok_and(|meta| meta.len() >= MAX_FILE_BYTES) {
        for age in (0..KEPT_FILES).rev() {
            let _ = fs::rename(file(folder, age), file(folder, age + 1));
        }
    }
    let is_new = !current.exists();
    let mut options = fs::OpenOptions::new();
    options.create(true).append(true).read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut open = options.open(&current)?;
    if is_new {
        crate::platform::owner_only::restrict_file(&current);
    }
    let mut line = String::new();
    // A line cut short by a crash must not swallow this one.
    if open.seek(SeekFrom::End(0))? > 0 {
        open.seek(SeekFrom::End(-1))?;
        let mut last = [0_u8; 1];
        open.read_exact(&mut last)?;
        if last[0] != b'\n' {
            line.push('\n');
        }
    }
    line.push_str(&entry.to_string());
    line.push('\n');
    open.write_all(line.as_bytes())
}

/// A short fixed word: nothing a message, an address or a token could pass through whole.
pub(super) fn word(value: &Value) -> Option<String> {
    let text: String = value
        .as_str()?
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '.' | ':' | '+' | '-'))
        .take(MAX_WORD)
        .collect();
    (!text.is_empty()).then_some(text)
}

/// Numbers, booleans and short words only, whatever the phone sent.
pub(super) fn clean_words(value: &Value) -> Map<String, Value> {
    value
        .as_object()
        .into_iter()
        .flatten()
        .take(MAX_ATTRS)
        .filter_map(|(key, value)| {
            let key = word(&Value::from(key.as_str()))?;
            let value = match value {
                Value::Number(_) | Value::Bool(_) => value.clone(),
                Value::String(_) => Value::from(word(value)?),
                _ => return None,
            };
            Some((key, value))
        })
        .collect()
}

fn clean_record(record: &Value) -> Option<Value> {
    let mut kept = Map::new();
    for key in ["seq", "at", "mono", "ms", "span", "parent"] {
        if record[key].is_number() {
            kept.insert(key.to_string(), record[key].clone());
        }
    }
    for key in ["kind", "name", "outcome"] {
        if let Some(value) = word(&record[key]) {
            kept.insert(key.to_string(), Value::from(value));
        }
    }
    kept.contains_key("name").then_some(())?;
    // A step of this computer's connection, or of the phone as a whole.
    kept.insert("here".to_string(), Value::from(record["here"] == true));
    let attrs = clean_words(&record["attrs"]);
    if !attrs.is_empty() {
        kept.insert("attrs".to_string(), Value::Object(attrs));
    }
    Some(Value::Object(kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(seq: u64) -> Value {
        json!({ "seq": seq, "kind": "event", "name": "net.changed", "at": 1, "mono": 1.5 })
    }

    fn run() -> Map<String, Value> {
        clean_words(&json!({ "id": "r1" }))
    }

    fn seqs(paths: &GxserverPaths) -> Vec<u64> {
        read_all(paths)
            .iter()
            .flat_map(|entry| entry["records"].as_array().cloned().unwrap_or_default())
            .filter_map(|record| record["seq"].as_u64())
            .collect()
    }

    #[test]
    fn a_hand_in_sent_again_is_stored_once() {
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        let keep = |records: &[Value]| {
            keep_records(&paths, "phone", &run(), Value::Null, records, 1).unwrap()
        };
        assert_eq!(keep(&[record(1), record(2)]), 2);
        assert_eq!(keep(&[record(1), record(2), record(3)]), 3);
        // As after a restart of gxserver.
        *NEWEST.lock().unwrap() = None;
        assert_eq!(keep(&[record(2), record(3)]), 3);
        assert_eq!(seqs(&paths), [1, 2, 3]);
    }

    #[test]
    fn a_record_keeps_only_numbers_and_short_words() {
        let kept = clean_record(&json!({
            "seq": 1, "name": "ssh.auth", "text": "hello",
            "attrs": { "route": "tailscale", "deep": { "a": 1 }, "long": "x".repeat(500) },
        }))
        .unwrap();
        assert!(kept.get("text").is_none());
        assert_eq!(kept["attrs"]["route"], "tailscale");
        assert!(kept["attrs"].get("deep").is_none());
        assert_eq!(kept["attrs"]["long"].as_str().unwrap().len(), MAX_WORD);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_open_the_files() {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().unwrap();
        let paths = crate::paths::get_gxserver_paths(Some(home.path().to_path_buf()));
        keep_records(&paths, "phone", &run(), Value::Null, &[record(1)], 1).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&folder(&paths)), 0o700);
        assert_eq!(mode(&file(&folder(&paths), 0)), 0o600);
    }
}
